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
fn three_lives_are_three_respawns_and_the_fourth_death_ends_the_game() {
    // T09-571: a respawn takes a life and is refused only to a player with none left.
    let mut mode = SinglePlayerCampaign::default();
    assert_eq!(mode.on_player_death(), DeathOutcome::Respawn);
    assert_eq!(mode.lives_left(), Some(2));
    assert_eq!(mode.on_player_death(), DeathOutcome::Respawn);
    assert_eq!(mode.lives_left(), Some(1));
    assert_eq!(mode.on_player_death(), DeathOutcome::Respawn);
    assert_eq!(mode.lives_left(), Some(0));
    assert!(!mode.is_game_over(), "the last respawn is still a respawn");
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
    assert_eq!(mode.on_player_death(), DeathOutcome::Respawn);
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

// ---- T09-050: score and the extra-life-every-10,000-points rule -------------------------------

#[test]
fn a_fresh_campaign_has_no_score() {
    assert_eq!(SinglePlayerCampaign::default().score(), 0);
}

#[test]
fn add_score_accumulates_and_grants_no_life_below_the_threshold() {
    let mut mode = SinglePlayerCampaign::default();
    assert_eq!(mode.add_score(100), 0);
    assert_eq!(mode.score(), 100);
    assert_eq!(mode.add_score(9_899), 0);
    assert_eq!(mode.score(), 9_999);
    assert_eq!(mode.lives_left(), Some(3), "still under 10,000");
}

#[test]
fn crossing_exactly_ten_thousand_grants_one_life() {
    let mut mode = SinglePlayerCampaign::default();
    assert_eq!(mode.add_score(9_999), 0);
    assert_eq!(
        mode.add_score(1),
        1,
        "9,999 -> 10,000 crosses one threshold"
    );
    assert_eq!(mode.score(), EXTRA_LIFE_SCORE);
    assert_eq!(mode.lives_left(), Some(4));
}

#[test]
fn a_single_delta_spanning_several_thresholds_grants_one_life_each() {
    let mut mode = SinglePlayerCampaign::default();
    assert_eq!(
        mode.add_score(25_000),
        2,
        "0 -> 25,000 crosses two thresholds"
    );
    assert_eq!(mode.lives_left(), Some(5));
    // A third threshold crossed by a later, smaller delta still counts.
    assert_eq!(mode.add_score(5_001), 1);
    assert_eq!(mode.score(), 30_001);
    assert_eq!(mode.lives_left(), Some(6));
}

#[test]
fn a_zero_delta_grants_nothing_and_changes_nothing() {
    let mut mode = SinglePlayerCampaign::default();
    mode.add_score(9_999);
    assert_eq!(mode.add_score(0), 0);
    assert_eq!(mode.score(), 9_999);
    assert_eq!(mode.lives_left(), Some(3));
}

#[test]
fn continue_after_game_over_does_not_touch_the_score() {
    let mut mode = SinglePlayerCampaign::new(GameRules::new(
        Difficulty::Normal,
        &DifficultyTable::PC,
        GameRuleToggles {
            max_lives: 1,
            ..GameRuleToggles::SINGLE_PLAYER
        },
    ));
    mode.add_score(500);
    mode.on_player_death();
    assert_eq!(mode.on_player_death(), DeathOutcome::GameOver);
    mode.continue_after_game_over();
    assert_eq!(
        mode.score(),
        500,
        "boot type 4, column B cell 4: score is left exactly as it is"
    );
}

#[test]
fn grant_life_adds_lives_with_no_score_attached() {
    let mut mode = SinglePlayerCampaign::default();
    mode.grant_life(1);
    assert_eq!(mode.lives_left(), Some(4));
    assert_eq!(mode.score(), 0, "grant_life carries no score of its own");
}

#[test]
fn score_accounting_is_deterministic() {
    let run = || {
        let mut mode = SinglePlayerCampaign::default();
        let mut trace = Vec::new();
        for delta in [100, 9_899, 1, 15_000] {
            trace.push((mode.add_score(delta), mode.score(), mode.lives_left()));
        }
        trace
    };
    assert_eq!(run(), run());
}

#[test]
fn lives_added_are_reported_once_whether_earned_or_picked_up() {
    let mut mode = SinglePlayerCampaign::default();
    assert_eq!(mode.take_lives_added(), 0);
    mode.add_score(EXTRA_LIFE_SCORE - 1);
    assert_eq!(mode.take_lives_added(), 0);
    mode.add_score(1);
    assert_eq!(mode.take_lives_added(), 1);
    assert_eq!(mode.take_lives_added(), 0);
    mode.grant_life(1);
    assert_eq!(mode.take_lives_added(), 1);
    mode.continue_after_game_over();
    assert_eq!(mode.take_lives_added(), 0);
}

#[test]
fn the_last_added_life_remembers_whether_the_score_gave_it() {
    let mut m = SinglePlayerCampaign::default();
    assert!(!m.last_life_by_score());
    m.grant_life(1);
    assert!(!m.last_life_by_score());
    m.add_score(200_000);
    assert!(m.last_life_by_score());
    m.grant_life(1);
    assert!(!m.last_life_by_score());
}
