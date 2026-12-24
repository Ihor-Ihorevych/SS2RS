//! The keys the original's menus give their texts (their `CTransString` values), for the texts of our menu that match one.
//!
//! The original's menu screens are data of the install: every label is a key `<Screen>.<gadget>.<property>` with an
//! English default, which a translation table of the install may answer (`docs/re/localization.md`). Our menu is drawn
//! by this crate, so the key of each of our labels is named here. **Stand-in:** a text of ours that no screen of the
//! original has takes a key of our own (`SS2RSMenu.*`); the co-op screens are not listed and read English.

use std::borrow::Cow;

use crate::l10n::StringTable;

/// `(page, our English text, key)`. The pages are the original's screens.
const KEYS: &[(&str, &str, &str)] = &[
    ("MainMenu", "SINGLE PLAYER", "MainMenu.lnkSinglePlayer.Name"),
    ("MainMenu", "MULTIPLAYER", "MainMenu.btnMultiplayer.Name"),
    ("MainMenu", "OPTIONS", "MainMenu.lnkOptions.Name"),
    ("MainMenu", "EXTRAS", "MainMenu.lnkExtras.Name"),
    ("MainMenu", "CHOOSE GAME FOLDER", "SS2RSMenu.ChooseFolder"),
    ("MainMenu", "ABOUT", "SS2RSMenu.About"),
    ("MainMenu", "QUIT", "MainMenu.btnQuit.Name"),
    ("MainMenu", "select", "MainMenu.bbrButtonBar.Right00"),
    ("Singleplayer", "SINGLEPLAY", "Singleplayer.lblCaption.Name"),
    (
        "Singleplayer",
        "CONTINUE PLAYING",
        "Singleplayer.btnContinuePlaying.Name",
    ),
    (
        "Singleplayer",
        "NEW GAME",
        "Singleplayer.lnkStartNewCampaign.Name",
    ),
    ("Singleplayer", "LOAD GAME", "Singleplayer.lnkLoadGame.Name"),
    (
        "Singleplayer",
        "CUSTOM LEVEL",
        "Singleplayer.lnkCustomLevel.Name",
    ),
    (
        "Singleplayer",
        "select",
        "Singleplayer.bbrButtonBar.Right00",
    ),
    ("Singleplayer", "back", "Singleplayer.bbrButtonBar.Left00"),
    (
        "SelectDifficulty",
        "SELECT DIFFICULTY",
        "SelectDifficulty.lblCaption.Name",
    ),
    (
        "SelectDifficulty",
        "TOURIST",
        "SelectDifficulty.btnTourist.Name",
    ),
    ("SelectDifficulty", "EASY", "SelectDifficulty.btnEasy.Name"),
    (
        "SelectDifficulty",
        "NORMAL",
        "SelectDifficulty.btnNormal.Name",
    ),
    ("SelectDifficulty", "HARD", "SelectDifficulty.btnHard.Name"),
    (
        "SelectDifficulty",
        "SERIOUS",
        "SelectDifficulty.btnSerious.Name",
    ),
    (
        "SelectDifficulty",
        "For FPS beginners.",
        "SelectDifficulty.Tourist",
    ),
    (
        "SelectDifficulty",
        "For casual FPS players.",
        "SelectDifficulty.Easy",
    ),
    (
        "SelectDifficulty",
        "For experienced FPS players.",
        "SelectDifficulty.Normal",
    ),
    (
        "SelectDifficulty",
        "For experienced Serious Sam players.",
        "SelectDifficulty.Hard",
    ),
    (
        "SelectDifficulty",
        "Are you serious?",
        "SelectDifficulty.Serious",
    ),
    (
        "SelectDifficulty",
        "select",
        "SelectDifficulty.bbrButtonBar.Right00",
    ),
    (
        "SelectDifficulty",
        "back",
        "SelectDifficulty.bbrButtonBar.Left00",
    ),
    (
        "InGameMenu",
        "CONTINUE PLAYING",
        "InGameMenu.btnContinuePlaying.Name",
    ),
    ("InGameMenu", "SAVE GAME", "InGameMenu.lnkSaveGame.Name"),
    ("InGameMenu", "LOAD GAME", "InGameMenu.lnkLoadGame.Name"),
    ("InGameMenu", "OPTIONS", "InGameMenu.lnkOptions.Name"),
    ("Cheats", "GIVE ALL ITEMS", "Cheats.btnGiveAllItems.Name"),
    ("Cheats", "GOD MODE", "Cheats.btnGodMode.Name"),
    (
        "Cheats",
        "KILL ALL ENEMIES",
        "Cheats.btnKillAllEnemies.Name",
    ),
    ("Cheats", "REFRESH HEALTH", "Cheats.btnRefreshHealth.Name"),
    ("Cheats", "TOGGLE GHOST", "Cheats.btnToggleGhost.Name"),
    ("Cheats", "select", "Cheats.bbrButtonBar.Right00"),
    ("Cheats", "back", "Cheats.bbrButtonBar.Left00"),
    ("InGameMenu", "QUIT", "InGameMenu.btnQuit.Name"),
    ("InGameMenu", "select", "InGameMenu.bbrButtonBar.Right00"),
    ("InGameMenu", "back", "InGameMenu.bbrButtonBar.Left00"),
    ("Options", "OPTIONS", "Options.lblCaption.Name"),
    ("Options", "select", "Options.bbrButtonBar.Right00"),
    ("Options", "back", "Options.bbrButtonBar.Left00"),
    ("SaveGame", "SAVE GAME", "SaveGame.lblCaption.Name"),
    ("SaveGame", "back", "SaveGame.bbrButtonBar.Left00"),
    ("LoadGame", "LOAD GAME", "LoadGame.lblCaption.Name"),
    ("LoadGame", "back", "LoadGame.bbrButtonBar.Left00"),
    ("Movies", "MOVIES", "Extras.lnkMovies.Name"),
    ("Movies", "back", "SelectMovie.bbrButtonBar.Left00"),
    (
        "ProfileSelection",
        "PROFILE SELECTION",
        "ProfileSelection.lblCaption.Name",
    ),
    (
        "ProfileSelection",
        "select",
        "ProfileSelection.bbrButtonBar.Right00",
    ),
    (
        "ProfileSelection",
        "back",
        "ProfileSelection.bbrButtonBar.Left00",
    ),
    ("Popup", "YES", "PopupMenuYesNo.btnYes.Name"),
    ("Popup", "NO", "PopupMenuYesNo.btnNo.Name"),
    ("Popup", "OVERWRITE?", "SaveGame.Overwrite"),
    ("Popup", "Enter name", "SaveGame.EnterName"),
    ("Popup", "Are you serious?", "MainMenu.ExitGame"),
    (
        "Popup",
        "Do you want to leave the game?\nAll progress in this chapter will be lost.",
        "InGameMenu.QuitGame",
    ),
    (
        "Popup",
        "Are you sure you want to restart this chapter?\nAll progress in this chapter will be lost.",
        "InGameMessage.RestartChapter",
    ),
    (
        "Popup",
        "A change has been detected.\nDo you want to apply these settings now?",
        "VideoOptionsMenu.Changed",
    ),
    (
        "Popup",
        "Apply these settings\n(this might take a while)?",
        "VideoOptionsMenu.Apply",
    ),
    (
        "Popup",
        "Restore default settings?",
        "OptionsMenu.ResetToDefaults",
    ),
    (
        "Popup",
        "Are you sure you want to delete this player?\nGame progress and settings will be lost.",
        "MainMenu.DeleteProfile",
    ),
    ("Statistics", "STATISTICS", "Statistics.lblCaption.Name"),
    ("Statistics", "SCORE:", "Statistics.lblCaptionScore.Name"),
    (
        "Statistics",
        "DIFFICULTY:",
        "Statistics.lblCaptionDifficulty.Name",
    ),
    ("Statistics", "KILLS:", "Statistics.lblCaptionKills.Name"),
    (
        "Statistics",
        "SECRETS:",
        "Statistics.lblCaptionSecrets.Name",
    ),
    ("Statistics", "LIVES:", "Statistics.lblCaptionLives.Name"),
    (
        "Statistics",
        "PLAYTIME:",
        "Statistics.lblCaptionPlaytime.Name",
    ),
    ("Statistics", "EST. TIME:", "Statistics.lblCaptionETA.Name"),
    (
        "Statistics",
        "TOTAL SCORE:",
        "Statistics.lblCaptionTotalScore.Name",
    ),
    (
        "Statistics",
        "BONUSES:",
        "Statistics.lblCaptionBonuses.Name",
    ),
    (
        "Statistics",
        "TIME BONUS:",
        "Statistics.lblCaptionTimeBonus.Name",
    ),
    (
        "Statistics",
        "TOTAL BONUS:",
        "Statistics.lblCaptionTotalBonus.Name",
    ),
    ("Statistics", "MEDAL:", "Statistics.lblCaptionMedal.Name"),
    ("Statistics", "YOU CHEATED!", "Statistics.lblCheated.Name"),
    ("Statistics", "TOURIST", "PlayerProfile.Difficulty.Tourist"),
    ("Statistics", "EASY", "PlayerProfile.Difficulty.Easy"),
    ("Statistics", "NORMAL", "PlayerProfile.Difficulty.Normal"),
    ("Statistics", "HARD", "PlayerProfile.Difficulty.Hard"),
    ("Statistics", "SERIOUS", "PlayerProfile.Difficulty.Serious"),
];

/// `text`, a text of ours on the screen `page`, in the language of `strings`; as it is without a key or a translation.
pub(crate) fn menu_text<'a>(strings: &StringTable, page: &str, text: &'a str) -> Cow<'a, str> {
    let key = KEYS
        .iter()
        .find(|(p, t, _)| *p == page && *t == text)
        .map(|(_, _, key)| *key);
    match key {
        Some(key) => Cow::Owned(strings.translate(&format!("{key}={text}")).into_owned()),
        None => Cow::Borrowed(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_text_is_looked_up_by_the_key_of_its_screen() {
        let mut table = StringTable::new();
        table.add_table("InGameMenu.btnQuit.Name=Raus\nInGameMenu.QuitGame=Eins?\\nZwei.\n");
        assert_eq!(menu_text(&table, "InGameMenu", "QUIT"), "Raus");
        assert_eq!(menu_text(&table, "MainMenu", "QUIT"), "QUIT");
        assert_eq!(menu_text(&table, "MainMenu", "unknown"), "unknown");
        let question = "Do you want to leave the game?\nAll progress in this chapter will be lost.";
        assert_eq!(menu_text(&table, "Popup", question), "Eins?\nZwei.");
    }

    #[test]
    fn every_question_of_single_player_has_a_key() {
        use crate::question::Question as Q;
        for question in [
            Q::QuitProgram,
            Q::LeaveGame,
            Q::RestartChapter,
            Q::ApplyChanges,
            Q::ApplySettings,
            Q::RestoreDefaults,
            Q::DeleteProfile,
        ] {
            let asked = question.lines().join("\n");
            assert!(
                KEYS.iter().any(|(p, t, _)| *p == "Popup" && *t == asked),
                "{question:?}"
            );
        }
    }

    #[test]
    fn no_screen_names_a_text_twice() {
        for (i, (page, text, _)) in KEYS.iter().enumerate() {
            assert!(
                KEYS[i + 1..].iter().all(|(p, t, _)| (p, t) != (page, text)),
                "{page} {text}"
            );
        }
    }
}
