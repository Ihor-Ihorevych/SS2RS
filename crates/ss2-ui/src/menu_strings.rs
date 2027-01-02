//! The keys the original's menus give their texts (their `CTransString` values), for the texts of our menu that match one.
//!
//! The original's menu screens are data of the install: every label is a key `<Screen>.<gadget>.<property>` with an
//! English default, which a translation table of the install may answer (`docs/re/localization.md`). Our menu is drawn
//! by this crate, so the key of each of our labels is named here. **Stand-in:** a text of ours that no screen of the
//! original has takes a key of our own (`SS2RSMenu.*`, `SS2RSAbout.*`), which `own_deu.txt` answers in German and `own_rus.txt`
//! in Russian (T10-194).

use std::borrow::Cow;

use crate::l10n::StringTable;

/// `(page, our English text, key)`. The pages are the original's screens.
pub(crate) const KEYS: &[(&str, &str, &str)] = &[
    ("MainMenu", "SINGLE PLAYER", "MainMenu.lnkSinglePlayer.Name"),
    ("MainMenu", "MULTIPLAYER", "MainMenu.btnMultiplayer.Name"),
    ("MainMenu", "OPTIONS", "MainMenu.lnkOptions.Name"),
    ("MainMenu", "PLAY DEMOS", "MainMenu.lnkPlayDemos.Name"),
    ("MainMenu", "EXTRAS", "MainMenu.lnkExtras.Name"),
    ("MainMenu", "CHOOSE GAME FOLDER", "SS2RSMenu.ChooseFolder"),
    ("MainMenu", "TELEGRAM GROUP", "SS2RSMenu.Group"),
    ("MainMenu", "WEBSITE", "SS2RSMenu.Website"),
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
    (
        "InGameMenu",
        "PROFILE SETTINGS",
        "InGameMenu.lnkPlayerSettings.Name",
    ),
    ("InGameMenu", "PLAYERS", "SS2RSMenu.Players"),
    ("InGameMenu", "RESTART CHAPTER", "SS2RSMenu.RestartChapter"),
    ("InGameMenu", "CHANGE LEVEL", "SS2RSMenu.ChangeLevel"),
    (
        "Levels",
        "SELECT LEVEL",
        "SelectSessionLevel.lblCaption.Name",
    ),
    ("Levels", "vote", "SS2RSMenu.Vote"),
    ("Levels", "back", "SelectMovie.bbrButtonBar.Left00"),
    ("Levels", "No levels.", "SS2RSMenu.NoLevels"),
    ("Players", "PLAYERS", "SS2RSMenu.Players"),
    ("Players", "throw out", "SS2RSMenu.ThrowOut"),
    ("Players", "back", "SelectMovie.bbrButtonBar.Left00"),
    (
        "Players",
        "Nobody else is in the game.",
        "SS2RSMenu.NobodyElse",
    ),
    ("Popup", "THROW OUT?", "SS2RSMenu.ThrowOutAsk"),
    ("Popup", "VOTE FOR IT?", "SS2RSMenu.VoteAsk"),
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
        "Are you sure you want to restart this level?\nAll progress in this level will be lost.",
        "SS2RSMenu.RestartLevel",
    ),
    (
        "Popup",
        "Start a new game?\nYour automatic save will be replaced.",
        "SS2RSMenu.NewGame",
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
        "Are you sure you want to continue playing?\nYour score will be frozen until the end of this level.",
        "InGameMessage.RestartLevel",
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
    (
        "MainMenu",
        "PROFILE SETTINGS",
        "MainMenu.lnkProfileSettings.Name",
    ),
    ("MainMenu", "SELECT MOD", "MainMenu.lnkSelectMod.Name"),
    ("Options", "ABOUT", "SS2RSMenu.About"),
    (
        "About",
        "SS2RS is an unofficial, open-source fan engine for Serious Sam 2.",
        "SS2RSAbout.1",
    ),
    (
        "About",
        "It is not affiliated with, endorsed by or sponsored by Croteam or Devolver Digital.",
        "SS2RSAbout.2",
    ),
    (
        "About",
        "It contains no game assets or code: you need your own copy of the game.",
        "SS2RSAbout.3",
    ),
    (
        "About",
        "\"Serious Sam\" and \"Serious Engine\" are trademarks of their respective owners.",
        "SS2RSAbout.4",
    ),
    (
        "About",
        "SS2RS is licensed under the Apache License 2.0. Copyright the SS2RS contributors.",
        "SS2RSAbout.5",
    ),
    (
        "About",
        "UI font: Inter Regular, Copyright The Inter Project Authors, SIL Open Font License 1.1.",
        "SS2RSAbout.6",
    ),
    (
        "About",
        "Other credits and licences: see the NOTICE and LICENSE files that come with the program.",
        "SS2RSAbout.7",
    ),
    (
        "GameOver",
        "CONTINUE PLAYING",
        "InGameMenu.btnContinuePlaying.Name",
    ),
    (
        "GameOver",
        "RESTART LEVEL",
        "InGameMenu.btnRestartLevel.Name",
    ),
    ("GameOver", "LOAD GAME", "InGameMenu.lnkLoadGame.Name"),
    ("GameOver", "select", "InGameMenu.bbrButtonBar.Right00"),
    ("GameOver", "back", "InGameMenu.bbrButtonBar.Left00"),
    (
        "ProfileSelection",
        "PROFILE SETTINGS",
        "ProfileOptions.lblCaption.Name",
    ),
    (
        "ProfileOptions",
        "CHANGE NAME",
        "ProfileOptions.lnkChangeName.Name",
    ),
    (
        "ProfileOptions",
        "KEYBOARD & MOUSE CONTROLS",
        "ProfileOptions.lnkControls.Name",
    ),
    (
        "ProfileOptions",
        "CONTROLLER CONTROLS",
        "ProfileOptions.lnkController.Name",
    ),
    (
        "ProfileOptions",
        "ADVANCED OPTIONS",
        "ProfileOptions.lnkGameOptions.Name",
    ),
    (
        "ProfileOptions",
        "MULTIPLAYER CHARACTERS",
        "ProfileOptions.btnMultiPlayerCharacters.Name",
    ),
    ("Popup", "OK", "PopupMenuOk.btnOk.Name"),
    ("Popup", "CANCEL", "PopupMenuCancel.btnCancel.Name"),
    ("Popup", "NEW PROFILE", "CreateNewProfile.lblCaption.Name"),
    ("Popup", "CHANGE NAME", "ChangeName.lblCaption.Name"),
    (
        "Popup",
        "Specify server address",
        "Multiplayer.SpecifyServer",
    ),
    ("Popup", "Port (UDP)", "SS2RSMenu.Port"),
    ("Popup", "Password (empty: none)", "SS2RSMenu.Password"),
    ("Popup", "Enter the password", "SS2RSMenu.EnterPassword"),
    (
        "Notice",
        "Player name is too short. Please type in valid name.",
        "Profile.NameTooShort",
    ),
    (
        "Notice",
        "Player name is already used. Please type in another name.",
        "Profile.DuplicatePlayerName",
    ),
    (
        "Notice",
        "Unable to create player. Please type in another name.",
        "Profile.FailedToCreatePlayer",
    ),
    (
        "Notice",
        "You have reached the maximum number of players. You must delete a player before you can make another.",
        "SS2RSMenu.TooManyProfiles",
    ),
    (
        "Notice",
        "This player keeps the saves and settings you had before players existed, so it cannot be deleted.",
        "SS2RSMenu.KeptProfile",
    ),
    ("Notice", "Wrong password.", "SS2RSMenu.WrongPassword"),
    (
        "Notice",
        "There is no text on the clipboard.",
        "SS2RSMenu.EmptyClipboard",
    ),
    (
        "Notice",
        "There are no levels to play.",
        "SS2RSMenu.NoneToPlay",
    ),
    (
        "Notice",
        "The port is a number from 1 to 65535",
        "SS2RSMenu.BadPort",
    ),
    ("Mods", "SELECT MOD", "ModSelection.lblCaption.Name"),
    ("Mods", "back", "ModSelection.bbrButtonBar.Left00"),
    ("Mods", "on / off", "SS2RSMenu.OnOff"),
    ("SaveGame", "save", "SaveGame.bbrButtonBar.Right00"),
    ("LoadGame", "load", "LoadGame.bbrButtonBar.Right00"),
    ("Movies", "play", "SS2RSMenu.Play"),
    ("Movies", "OPENING", "SS2RSMovies.Opening"),
    ("Movies", "ENDING AND CREDITS", "SS2RSMovies.Ending"),
    ("Movies", "TRAILER", "SS2RSMovies.Trailer"),
    ("Movies", "TRAILER 2", "SS2RSMovies.Trailer2"),
    ("Movies", "EPISODE", "SS2RSMovies.EpisodeCaps"),
    ("Movies", "INTRO", "SS2RSMovies.IntroCaps"),
    ("Movies", "OUTRO", "SS2RSMovies.OutroCaps"),
    ("Movies", "episode", "SS2RSMovies.Episode"),
    ("Movies", "intro", "SS2RSMovies.Intro"),
    ("Movies", "outro", "SS2RSMovies.Outro"),
    ("Statistics", "continue", "Statistics.bbrButtonBar.Right00"),
    ("Statistics", "back", "Statistics.bbrButtonBar.Left00"),
    ("Statistics", "CONTINUE", "SS2RSMenu.Continue"),
    (
        "Statistics",
        "WAITING FOR THE HOST...",
        "SS2RSMenu.WaitingForHostCaps",
    ),
    ("Statistics", "leave the game", "SS2RSMenu.LeaveGame"),
    (
        "Statistics",
        "waiting for the host...",
        "SS2RSMenu.WaitingForHost",
    ),
    ("Panel", "Press a button...", "SS2RSPanel.Press"),
    ("Panel", "Press a key...", "SS2RSPanel.PressKey"),
    (
        "Panel",
        "Type the text. Enter keeps it, Esc leaves it as it was.",
        "SS2RSPanel.Typing",
    ),
    (
        "Panel",
        "Press the pad button to use. Start or Esc keeps the old one, Delete takes it away.",
        "SS2RSPanel.PadCapture",
    ),
    (
        "Panel",
        "Press the key or mouse button to use. Delete takes the keys away, Esc keeps them.",
        "SS2RSPanel.KeyCapture",
    ),
    (
        "Panel",
        "Enter then type; Enter keeps the text.",
        "SS2RSPanel.TextRow",
    ),
    (
        "Panel",
        "Enter, then a pad button rebinds it: the new one goes first, the one before stays second, and no other action keeps it.",
        "SS2RSPanel.PadRow",
    ),
    (
        "Panel",
        "Enter then a key rebinds it: the new key goes first, the one before stays second, and no other action keeps it.",
        "SS2RSPanel.KeyRow",
    ),
    (
        "Panel",
        "* Marked values wait for Apply; the display mode and the resolution ask before they stay.",
        "SS2RSPanel.Pending",
    ),
    (
        "Panel",
        "Left and right change a value. Most take effect at once; the display mode and the resolution wait for Apply; anti-aliasing applies on the next level load.",
        "SS2RSPanel.Video",
    ),
    (
        "Panel",
        "Left and right move the slider; a press or a drag along its bar sets it. It takes effect at once.",
        "SS2RSPanel.Slider",
    ),
    (
        "Panel",
        "Left and right change a value; it takes effect at once.",
        "SS2RSPanel.Choice",
    ),
    (
        "Panel",
        "Multisampling (2x to 16x) or FXAA; takes effect when the next level loads.",
        "SS2RSPanel.RowAa",
    ),
    (
        "Panel",
        "Grass and pebbles. From the next level.",
        "SS2RSPanel.RowGrass",
    ),
    (
        "Panel",
        "How many pieces of broken things lie about.",
        "SS2RSPanel.RowDebris",
    ),
    (
        "Panel",
        "Where the HUD sits on a screen wider than 16:9: near the middle, or out to 21:9.",
        "SS2RSPanel.RowHudWide",
    ),
    (
        "Panel",
        "The size of the HUD, the menus, the chat and the scoreboard.",
        "SS2RSPanel.RowUiSize",
    ),
    (
        "Panel",
        "Of the game's texts. Auto takes the language of the install or of the system.",
        "SS2RSPanel.RowLanguage",
    ),
    (
        "Panel",
        "A weapon you pick up comes to your hand at once.",
        "SS2RSPanel.RowWeaponChange",
    ),
    (
        "Panel",
        "The view leans as you go sideways.",
        "SS2RSPanel.RowViewBobbing",
    ),
    (
        "Panel",
        "Sam jumps onto low things by himself.",
        "SS2RSPanel.RowAutoJump",
    ),
    (
        "Panel",
        "The size of a window, or of exclusive fullscreen. Borderless fullscreen always has the screen's own size.",
        "SS2RSPanel.RowResolution",
    ),
    (
        "Panel",
        "In a friend's co-op game the host's difficulty holds. This is the difficulty of your own next game.",
        "SS2RSPanel.RowDifficultyGuest",
    ),
    (
        "Panel",
        "In a friend's co-op game the host's rule holds. This is for your own next game.",
        "SS2RSPanel.RowRuleGuest",
    ),
    (
        "Panel",
        "For a key or a gamepad's button. The RUN button on the screen always switches.",
        "SS2RSPanel.RowSprintTouch",
    ),
    (
        "Panel",
        "The view a level or a new life starts with.",
        "SS2RSPanel.RowThirdPerson",
    ),
    (
        "Panel",
        "Combo weapons: the first fire button is the left hand's. On a gamepad it is the reverse.",
        "SS2RSPanel.RowFlipFire",
    ),
    (
        "Panel",
        "Keep these settings? Reverting in {n} s",
        "SS2RSPanel.Keep",
    ),
    ("Panel", "Keep these settings?", "SS2RSPanel.KeepShort"),
    (
        "Panel",
        "Enter keeps them, Esc goes back to the old ones.",
        "SS2RSPanel.KeepHelp",
    ),
    (
        "Panel",
        "Type the text. Start keeps it, B leaves it as it was.",
        "SS2RSPanel.TypingPad",
    ),
    (
        "Panel",
        "Press the pad button to use. Start keeps the old one.",
        "SS2RSPanel.PadCapturePad",
    ),
    (
        "Panel",
        "Press the key or mouse button to use. B keeps the old ones.",
        "SS2RSPanel.KeyCapturePad",
    ),
    (
        "Panel",
        "A, then type; Start keeps the text.",
        "SS2RSPanel.TextRowPad",
    ),
    (
        "Panel",
        "A, then a pad button rebinds it: the new one goes first, the one before stays second, and no other action keeps it. X clears it.",
        "SS2RSPanel.PadRowPad",
    ),
    (
        "Panel",
        "A, then a key rebinds it: the new key goes first, the one before stays second, and no other action keeps it. X clears it.",
        "SS2RSPanel.KeyRowPad",
    ),
    (
        "Panel",
        "A keeps them, B goes back to the old ones.",
        "SS2RSPanel.KeepHelpPad",
    ),
    (
        "Panel",
        "Type the text. ENTER keeps it, cancel leaves it as it was.",
        "SS2RSPanel.TypingTouch",
    ),
    (
        "Panel",
        "Press the pad button to use. A tap keeps the old one.",
        "SS2RSPanel.PadCaptureTouch",
    ),
    (
        "Panel",
        "Press the key or mouse button to use. A tap keeps the old ones.",
        "SS2RSPanel.KeyCaptureTouch",
    ),
    (
        "Panel",
        "Tap it, then type; ENTER keeps the text.",
        "SS2RSPanel.TextRowTouch",
    ),
    (
        "Panel",
        "Tap it, then press a pad button: the new one goes first, the one before stays second, and no other action keeps it.",
        "SS2RSPanel.PadRowTouch",
    ),
    (
        "Panel",
        "Tap it, then press a key: the new key goes first, the one before stays second, and no other action keeps it.",
        "SS2RSPanel.KeyRowTouch",
    ),
    (
        "Panel",
        "YES keeps them, NO goes back to the old ones.",
        "SS2RSPanel.KeepHelpTouch",
    ),
    (
        "Panel",
        "Tap a value to change it, or the arrows beside it. Most take effect at once; the display mode and the resolution wait for Apply; anti-aliasing applies on the next level load.",
        "SS2RSPanel.VideoTouch",
    ),
    (
        "Panel",
        "Tap its bar or drag along it to set it. It takes effect at once.",
        "SS2RSPanel.SliderTouch",
    ),
    (
        "Panel",
        "Tap a value to change it, or the arrows beside it. It takes effect at once.",
        "SS2RSPanel.ChoiceTouch",
    ),
    ("Panel", "Apply", "SS2RSPanel.Apply"),
    ("Panel", "Defaults", "SS2RSPanel.Defaults"),
    ("Panel", "Back", "SS2RSPanel.Back"),
    ("Popup", "Leave the game?", "SS2RSMenu.LeaveCoop"),
    (
        "Popup",
        "A new version of SS2RS is out.\nDownload it now?",
        "SS2RSMenu.UpdateGame",
    ),
    (
        "Popup",
        "A new version of SS2RS is out.\nTo install it, open the downloaded file; your saves and settings are kept.\nDownload it now?",
        "SS2RSMenu.UpdateGameOnPhone",
    ),
    (
        "Popup",
        "The new version is ready.\nRestart the game now?",
        "SS2RSMenu.RestartProgram",
    ),
    (
        "Popup",
        "Leave? This ends the game for everybody.",
        "SS2RSMenu.LeaveHosted",
    ),
    ("Coop", "MULTIPLAYER", "Multiplayer.lblCaption.Name"),
    ("Coop", "GAME HOSTS", "ServerList.lblCaption.Name"),
    (
        "Coop",
        "SESSION SETTINGS",
        "SessionSettings.lblCaption.Name",
    ),
    (
        "Coop",
        "COOPERATIVE SETTINGS",
        "SessionSettings.lnkCooperativeSettings.Name",
    ),
    (
        "Coop",
        "COOPERATIVE ITEM SETTINGS",
        "SessionSettings.lnkCooperativeItemSettings.Name",
    ),
    ("Coop", "SELECT LEVEL", "SelectSessionLevel.lblCaption.Name"),
    ("Coop", "SELECT CHARACTER", "SS2RSMenu.SelectCharacter"),
    ("Coop", "FIND MATCH", "OptiMatch.lblCaptionPC.Name"),
    ("Coop", "CREATE NEW MATCH", "SS2RSMenu.CreateMatch"),
    ("Coop", "SPECIFY SERVER", "SS2RSMenu.SpecifyServer"),
    ("Coop", "PASTE SERVER ADDRESS", "SS2RSMenu.PasteAddress"),
    ("Coop", "PLAYER NAME", "SS2RSMenu.PlayerName"),
    ("Coop", "CHARACTER", "SS2RSMenu.Character"),
    ("Coop", "PORT (UDP)", "SS2RSMenu.PortRow"),
    ("Coop", "PASSWORD", "SS2RSMenu.PasswordRow"),
    (
        "Coop",
        "MAX PLAYERS",
        "SessionSettings.islMaxPlayersPC.Name",
    ),
    (
        "Coop",
        "DIFFICULTY",
        "CooperativeSettings.opslDifficulty.Name",
    ),
    ("Coop", "USE LIVES", "CooperativeSettings.opslUseLives.Name"),
    ("Coop", "LIVES", "CooperativeSettings.islNumLives.Name"),
    (
        "Coop",
        "FRIENDLY FIRE",
        "CooperativeSettings.opslFriendlyFire.Name",
    ),
    (
        "Coop",
        "RESPAWN IN PLACE",
        "CooperativeSettings.opslRespawnInPlace.Name",
    ),
    (
        "Coop",
        "ROCKET JUMPING",
        "CooperativeSettings.opslEnableRocketJumping.Name",
    ),
    (
        "Coop",
        "INFINITE AMMO",
        "SessionSettings.opslInfiniteAmmo.Name",
    ),
    (
        "Coop",
        "ENEMIES PER PLAYER %",
        "CooperativeSettings.opslEnemyMultiplierPerPlayer.Name",
    ),
    (
        "Coop",
        "STRENGTH PER PLAYER %",
        "CooperativeSettings.opslEnemyStrengthPerPlayer.Name",
    ),
    (
        "Coop",
        "WEAPONS STAY",
        "CooperativeSettings.opslWeaponsStay.Name",
    ),
    (
        "Coop",
        "AMMO STAYS",
        "CooperativeSettings.opslAmmoStays.Name",
    ),
    (
        "Coop",
        "HEALTH AND ARMOR STAY",
        "CooperativeSettings.opslHealthArmorStays.Name",
    ),
    (
        "Coop",
        "DISABLE SERIOUS BOMBS",
        "CooperativeSettings.opslDisableSeriousBombs.Name",
    ),
    ("Coop", "YES", "CooperativeSettings.opslUseLives.Option00"),
    ("Coop", "NO", "CooperativeSettings.opslUseLives.Option01"),
    ("Coop", "NONE", "SS2RSMenu.None"),
    (
        "Coop",
        "TOURIST",
        "CooperativeSettings.opslDifficulty.Option00",
    ),
    (
        "Coop",
        "EASY",
        "CooperativeSettings.opslDifficulty.Option01",
    ),
    (
        "Coop",
        "NORMAL",
        "CooperativeSettings.opslDifficulty.Option02",
    ),
    (
        "Coop",
        "HARD",
        "CooperativeSettings.opslDifficulty.Option03",
    ),
    (
        "Coop",
        "SERIOUS",
        "CooperativeSettings.opslDifficulty.Option04",
    ),
    (
        "Coop",
        "Looking for games on your network...",
        "SS2RSMenu.LookingForGames",
    ),
    ("Coop", "F2 specify IP", "SS2RSMenu.KeySpecifyIp"),
    ("Coop", "INS create match", "SS2RSMenu.KeyCreateMatch"),
    ("ProfileSelection", "INS new", "SS2RSMenu.KeyNewProfile"),
    (
        "ProfileSelection",
        "DEL delete",
        "SS2RSMenu.KeyDeleteProfile",
    ),
    (
        "ProfileSelection",
        "DELETE WHICH PROFILE?",
        "SS2RSMenu.DeleteWhich",
    ),
    ("SelectDifficulty", "F1 settings", "SS2RSMenu.KeySetup"),
    (
        "Panel",
        "Co-op only: every player can take each ammunition pack once.",
        "SS2RSPanel.Hint.ammo_stays",
    ),
    (
        "Panel",
        "Co-op only: nobody finds or gets a Serious Bomb.",
        "SS2RSPanel.Hint.disable_serious_bombs",
    ),
    (
        "Panel",
        "How many times each spawner makes its enemies. From the next level.",
        "SS2RSPanel.Hint.enemy_multiplier",
    ),
    (
        "Panel",
        "Co-op only: per cent of one more enemy for each player in the game.",
        "SS2RSPanel.Hint.enemy_multiplier_per_player",
    ),
    (
        "Panel",
        "Co-op only: per cent of extra enemy toughness for each extra player.",
        "SS2RSPanel.Hint.enemy_strength_per_player",
    ),
    (
        "Panel",
        "Per cent of extra toughness of every enemy. From the next level.",
        "SS2RSPanel.Hint.extra_enemy_strength",
    ),
    (
        "Panel",
        "Co-op only: players can hurt each other.",
        "SS2RSPanel.Hint.friendly_fire",
    ),
    (
        "Panel",
        "Co-op only: every player can take each health and armor item once.",
        "SS2RSPanel.Hint.health_armor_stay",
    ),
    (
        "Panel",
        "The port a game you host listens on. Friends need it open on your router.",
        "SS2RSPanel.Hint.host_port",
    ),
    (
        "Panel",
        "Shooting costs no ammunition. Applies at once.",
        "SS2RSPanel.Hint.infinite_ammo",
    ),
    (
        "Panel",
        "When the game starts it asks GitHub for a newer version. It downloads one only if you say yes.",
        "SS2RSPanel.Hint.look_for_updates",
    ),
    (
        "Panel",
        "How many lives a new game starts with (only when lives are used).",
        "SS2RSPanel.Hint.max_lives",
    ),
    (
        "Panel",
        "How many players a game you host takes, you included. From the next game.",
        "SS2RSPanel.Hint.max_players",
    ),
    (
        "Panel",
        "Shows ping, loss and traffic in a corner during a co-op game.",
        "SS2RSPanel.Hint.net_graph",
    ),
    (
        "Panel",
        "Host only: asks your router (UPnP) to forward the host port while you host. From the next game.",
        "SS2RSPanel.Hint.open_router_port",
    ),
    (
        "Panel",
        "Your name in a co-op game. Enter, then type; Enter keeps it.",
        "SS2RSPanel.Hint.player_name",
    ),
    (
        "Panel",
        "Keeps the next co-op games you join as files, with names and chat, to watch them again or to report a fault.",
        "SS2RSPanel.Hint.record_games",
    ),
    (
        "Panel",
        "Your name in a co-op game. A, then type; Start keeps it.",
        "SS2RSPanel.Hint.player_name_pad",
    ),
    (
        "Panel",
        "Your name in a co-op game. Tap it, then type; ENTER keeps it.",
        "SS2RSPanel.Hint.player_name_touch",
    ),
    (
        "Panel",
        "Co-op only: you come back where you died, not where the chapter starts.",
        "SS2RSPanel.Hint.respawn_in_place",
    ),
    (
        "Panel",
        "Your own rockets throw you into the air. Applies at once.",
        "SS2RSPanel.Hint.rocket_jumping",
    ),
    (
        "Panel",
        "The scoreboard (held in a co-op game) lists each player's ping and loss.",
        "SS2RSPanel.Hint.scoreboard_ping",
    ),
    (
        "Panel",
        "Off: you come back after every death without losing anything but time.",
        "SS2RSPanel.Hint.use_lives",
    ),
    (
        "Panel",
        "Co-op only: every player can take each weapon once. Off: the first one takes it.",
        "SS2RSPanel.Hint.weapons_stay",
    ),
    ("Panel", "MOVE AND RESIZE BUTTONS", "SS2RSPanel.Arrange"),
    (
        "Panel",
        "A short tick when you press a button. Off if your phone's touch vibration is off.",
        "SS2RSPanel.Hint.touch_haptics",
    ),
    ("Coop", "select", "ServerList.bbrButtonBar.Right00"),
    ("Coop", "back", "ServerList.bbrButtonBar.Left00"),
];

/// `text`, a text of ours on the screen `page` ("Panel", "Coop", ...), in the language of `strings`; as it is without a key or a translation.
pub fn menu_text<'a>(strings: &StringTable, page: &str, text: &'a str) -> Cow<'a, str> {
    let key = KEYS
        .iter()
        .find(|(p, t, _)| *p == page && *t == text)
        .map(|(_, _, key)| *key);
    match key {
        Some(key) => Cow::Owned(strings.translate(&format!("{key}={text}")).into_owned()),
        // A message of ours that is built in parts (`crate::own_text`).
        None => crate::own_text::say(strings, text),
    }
}

/// What the parts of a line about a save stand apart by ("NORMAL   played 1:02:03").
pub(crate) const PART_GAP: &str = "   ";

/// A line of several parts, as of a save or of a player in the statistics, in the language of `strings`, part by part (T10-186): the difficulty by the original's own word, the
/// others by ours.
pub fn detail_text(strings: &StringTable, line: &str) -> String {
    let said = |part| menu_text(strings, "Statistics", part);
    let parts: Vec<_> = line.split(PART_GAP).map(said).collect();
    parts.join(PART_GAP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::l10n::own_table;

    /// T10-200: the numbers of a player in a co-op game's statistics are said in the language, each of them.
    #[test]
    fn the_numbers_of_a_player_are_said_in_the_language() {
        let line = "score 700   kills 7   deaths 2";
        for (language, want) in [
            ("deu", "Punkte 700   Abschüsse 7   Tode 2"),
            ("rus", "очки 700   убито 7   смерти 2"),
        ] {
            assert_eq!(detail_text(&own_table(language), line), want);
        }
        assert_eq!(detail_text(&StringTable::new(), line), line);
    }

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
    fn every_text_of_the_about_page_and_the_own_menu_words_has_a_german_and_a_russian_line() {
        use crate::menu::{Item, ScreenId, items};
        for item in items(ScreenId::About) {
            if let Item::Text { line } = item {
                assert!(
                    KEYS.iter().any(|(p, t, _)| *p == "About" && t == line),
                    "{line}"
                );
            }
        }
        for (language, own) in [
            ("German", include_str!("own_deu.txt")),
            ("Russian", include_str!("own_rus.txt")),
        ] {
            for (_, text, key) in KEYS {
                if key.starts_with("SS2RS") {
                    let start = format!("{key}=");
                    assert!(
                        own.lines().any(|l| l.starts_with(&start)),
                        "{language}: {text}"
                    );
                }
            }
        }
    }

    /// T10-217: the movies that belong to no level and what each movie is.
    #[test]
    fn the_movie_page_is_said_in_the_language() {
        let (german, russian) = (own_table("deu"), own_table("rus"));
        assert_eq!(menu_text(&german, "Movies", "OPENING"), "VORSPANN");
        assert_eq!(menu_text(&russian, "Movies", "EPISODE"), "ЭПИЗОД");
        assert_eq!(menu_text(&russian, "Movies", "outro"), "конец");
        assert_eq!(menu_text(&russian, "Movies", "KWONGO"), "KWONGO");
    }

    #[test]
    fn a_line_about_a_save_is_said_part_by_part() {
        let mut table = crate::l10n::own_table("deu");
        table.add_table("PlayerProfile.Difficulty.Easy=LEICHT\n");
        let said = |line| detail_text(&table, line);
        assert_eq!(said("EASY   played 1:02:03"), "LEICHT   gespielt 1:02:03");
        assert_eq!(said("score 12500"), "Punkte 12500");
        assert_eq!(
            said("kills 3/40   secrets 1/4"),
            "Abschüsse 3/40   Geheimnisse 1/4"
        );
        assert_eq!(said("mods: Renovation, Extra"), "Mods: Renovation, Extra");
        let english = "NORMAL   played 0:00:05";
        assert_eq!(detail_text(&StringTable::new(), english), english);
    }

    /// T10-194: the same lines in Russian, the count of kills and secrets as it was, the time of a save in the words that need no ending.
    #[test]
    fn a_line_about_a_save_is_said_in_russian() {
        let table = crate::l10n::own_table("rus");
        let said = |line| detail_text(&table, line);
        // T10-195: the difficulty's word is the original's key, now said in Russian too.
        assert_eq!(
            said("NORMAL   played 1:02:03"),
            "НОРМАЛЬНЫЙ   сыграно 1:02:03"
        );
        assert_eq!(said("score 12500"), "очки 12500");
        assert_eq!(said("kills 3/40   secrets 1/4"), "убито 3/40   секреты 1/4");
        assert_eq!(said("played 5 min ago"), "сыграно 5 мин. назад");
        assert_eq!(said("played just now"), "сыграно только что");
        assert_eq!(menu_text(&table, "Statistics", "CONTINUE"), "ПРОДОЛЖИТЬ");
        assert_eq!(menu_text(&table, "Panel", "Apply"), "Применить");
    }

    #[test]
    fn the_end_screens_and_popups_take_the_original_s_keys() {
        let mut table = StringTable::new();
        table.add_table("InGameMenu.btnRestartLevel.Name=Nochmal\nPopupMenuOk.btnOk.Name=Gut\n");
        assert_eq!(menu_text(&table, "GameOver", "RESTART LEVEL"), "Nochmal");
        assert_eq!(menu_text(&table, "Popup", "OK"), "Gut");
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
