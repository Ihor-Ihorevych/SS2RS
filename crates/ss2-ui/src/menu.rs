//! Menu model: screens, items, focus navigation and the commands the app must act on.

use crate::geometry::Vec2;
use crate::options_panel::OptionsPanel;
use crate::question::{Answer, Asked, Question, QuestionView};
use crate::side_actions::Side;
use ss2_core::input::NavInput;
use ss2_core::settings::Settings;

/// Volume slider step and number of steps across `0.0..=1.0`.
pub(crate) const STEP: f32 = 0.05;
pub(crate) const MAX_STEPS: i32 = 20;

/// Which menu screen is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenId {
    /// The main menu.
    Main,
    /// The main menu when there is a saved game to continue ([`Menu::set_can_continue`]).
    MainContinue,
    /// Video/audio options.
    Options,
    /// The in-game pause menu.
    Pause,
    /// The unofficial-fan-engine notice, the licence and the third-party credits.
    About,
    /// Shown once the app is told the session has run out of lives (T09-054,
    /// `ss2_game::play::PlaySession::game_over`): "Continue Playing" / "Restart Level"
    /// (`docs/re/chapter-restore-players.md` §1, boot types 4/5).
    GameOver,
    /// The original's main menu (T10-047, [`Menu::set_original`]).
    Title,
    /// The original's single player screen without a saved game.
    SingleNew,
    /// The single player screen with "Continue Playing".
    SingleContinue,
    /// The original's difficulty choice for a new game.
    Difficulty,
    /// The pause menu with the original's labels.
    PauseOriginal,
    /// The pause menu of a co-op host: with the list of the players (T10-018b).
    PauseHost,
    /// The pause menu of a guest of a server nobody sits at (T08-177): with what its players vote on, and without the saves, which are
    /// the host's.
    PauseServer,
    /// [`Self::PauseServer`] where the players may vote for another level too (T10-151).
    PauseServerLevels,
    /// The cheat panel over the pause menu (T10-157).
    Cheats,
}

/// Input events the menu understands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UiInput {
    /// Keyboard/gamepad navigation.
    Nav(NavInput),
    /// Pointer moved (canvas units).
    PointerMoved(Vec2),
    /// Pointer button pressed (canvas units).
    PointerPressed(Vec2),
    /// Pointer button released (canvas units).
    PointerReleased(Vec2),
}

/// What the app must do in response to menu input.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuCommand {
    /// Start a new game: the list of levels.
    StartGame,
    /// "New Game" with a difficulty chosen, 0 (Tourist) to 4 (Serious): the campaign from its first level.
    NewCampaign(u8),
    /// "Continue" on the main menu: load the last saved game.
    ContinueGame,
    /// "Save Game" on the pause menu: show the save list (T10-033; the quick save is F6).
    SaveGame,
    /// "Load Game" on the pause, game-over and single player menus: show the load list (the quick load is F9).
    LoadGame,
    /// Leave the pause menu and continue playing.
    Resume,
    /// Leave the game and show the main menu.
    QuitToMenu,
    /// Exit the application.
    Quit,
    /// Show the first-run wizard again to choose another game folder (T10-035).
    ChooseGameFolder,
    /// "Continue Playing" on the game-over screen: respawn, a single player without lives (T09-802)
    /// (`PlaySession::continue_after_game_over`).
    ContinuePlaying,
    /// "Restart Level" on the game-over screen: boot type 5, a fresh session of the same level.
    RestartLevel,
    /// "Restart Chapter" of the in-game menu, once the question was answered yes (T09-241, boot type 3): the world
    /// goes back to the current chapter and the player to the chapter's saved player. Never sent on a co-op client.
    RestartChapter,
    /// "Single Player" of the original's main menu: the host shows the profile list first and, when the player has chosen
    /// a profile, calls [`Menu::open_single`] (T10-094).
    OpenProfiles,
    /// "Profile Settings" of the original's main menu (T10-095): the host shows the profile list, and the profile chosen there opens the page of the player's
    /// own settings.
    OpenProfileSettings,
    /// "Co-op" of the main menu (T08-044): the host shows the host and join screen.
    OpenCoop,
    /// "Play Demos" of the main menu (T10-165, the original's `lnkPlayDemos`): the host shows the list of the demos.
    OpenDemos,
    /// "Extras" of the main menu (T10-091): the host shows the list of the game's movies.
    OpenExtras,
    /// "Select Mod" of the main menu (T13-007, the original's `lnkSelectMod`): the host shows the list of the install's mods.
    OpenMods,
    /// "Telegram Group" of the main menu (T10-171): the host opens the project's group outside the game.
    OpenGroup,
    /// "Website" of the main menu (T10-229): the host opens the project's page outside the game.
    OpenWebsite,
    /// [`Question::UpdateGame`] was answered yes (T12-029): the host fetches the new version.
    UpdateGame,
    /// [`Question::RestartProgram`] was answered yes (T12-029): the program ends and the new version starts.
    RestartProgram,
    /// "Players" of a co-op host's pause menu (T10-018b): the host shows who is in the game, to throw one out.
    OpenPlayers,
    /// "Change Level" of a server's pause menu (T10-151): the host shows the levels, to vote for one.
    OpenLevelVote,
    /// Open the single-player set-up over the difficulty screen (T10-164).
    OpenSetup,
    /// A setting changed; carries the full new settings. Only the built-in options screen (no panel attached, see [`Menu::set_options_panel`]) sends this.
    SettingsChanged(Settings),
    /// The player opened the options screen: build the settings screen from the settings in force now and attach it with [`Menu::set_options_panel`]
    /// (T04-052). Until it is attached the screen shows the built-in rows of [`Settings`].
    OpenOptions,
    /// The applied values of the attached options screen ([`Menu::options_screen`]) changed (an edit, Apply, Defaults, a countdown kept or put back): read them
    /// and put them to work.
    OptionsApplied,
    /// The Video page's Auto detect quality button: the host tests the machine and calls [`Menu::options_auto_detect`].
    AutoDetectQuality,
    /// The Controls page's button that opens the screen on which the touch controls are arranged (T03-105).
    ArrangeTouch,
    /// A button of the cheat panel (T10-157): the host runs the console's command for it.
    Cheat(CheatButton),
}

/// The buttons of the cheat panel: those of the original's that the console has a command for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheatButton {
    /// Health back to the most there is.
    Health,
    /// Every weapon with full ammunition.
    GiveAll,
    /// God mode on or off.
    God,
    /// Every enemy of the level dies.
    KillAll,
    /// Flying through walls on or off.
    Ghost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToggleSetting {
    Vsync,
    Fullscreen,
    ComboWeapons,
    VerticalWeaponsList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SliderSetting {
    Master,
    Music,
    Sfx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    StartGame,
    ContinueGame,
    SaveGame,
    LoadGame,
    Resume,
    QuitToMenu,
    Quit,
    ChooseGameFolder,
    ContinuePlaying,
    RestartLevel,
    NewCampaign(u8),
    /// The in-game menu's "Restart Chapter": asks first, and does nothing on a co-op client (T09-241).
    AskRestartChapter,
    Cheat(CheatButton),
    Open(ScreenId),
    /// The profile list before the single player screen (T10-094).
    Profiles,
    /// The profile list before the page of the player's settings (T10-095).
    ProfileSettings,
    /// The co-op screen (T08-044).
    Coop,
    /// The demos (T10-165).
    Demos,
    /// The movies (T10-091).
    Extras,
    /// The mods of the install (T13-007).
    Mods,
    /// The project's Telegram group (T10-171).
    Group,
    /// The project's website (T10-229).
    Website,
    /// The players of the game this machine hosts (T10-018b).
    Players,
    /// The levels to vote for (T10-151).
    Levels,
    /// Ask the question first (the original's screens): "yes" does what the plain quit would.
    Ask(Question),
    Back,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Item {
    Button {
        label: &'static str,
        action: Action,
    },
    Toggle {
        label: &'static str,
        setting: ToggleSetting,
    },
    Slider {
        label: &'static str,
        setting: SliderSetting,
    },
    Spacer,
    /// A line of read-only text (never focused or clicked).
    Text {
        line: &'static str,
    },
}

impl Item {
    /// Its text; a spacer has none.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Item::Button { label, .. }
            | Item::Toggle { label, .. }
            | Item::Slider { label, .. }
            | Item::Text { line: label } => label,
            Item::Spacer => "",
        }
    }
}

pub(crate) fn title(screen: ScreenId) -> &'static str {
    match screen {
        ScreenId::Main | ScreenId::MainContinue | ScreenId::Title => "SS2RS",
        ScreenId::SingleNew | ScreenId::SingleContinue => "Single Player",
        ScreenId::Difficulty => "Select Difficulty",
        ScreenId::Options => "Options",
        ScreenId::Pause
        | ScreenId::PauseOriginal
        | ScreenId::PauseHost
        | ScreenId::PauseServer
        | ScreenId::PauseServerLevels => "Paused",
        ScreenId::About => "About",
        ScreenId::GameOver => "Game Over",
        ScreenId::Cheats => "Cheats",
    }
}

pub(crate) fn items(screen: ScreenId) -> &'static [Item] {
    use Action::*;
    match screen {
        ScreenId::Main => &[
            Item::Button {
                label: "New Game",
                action: StartGame,
            },
            Item::Button {
                label: "Options",
                action: Open(ScreenId::Options),
            },
            Item::Button {
                label: "Choose Game Folder...",
                action: ChooseGameFolder,
            },
            Item::Button {
                label: "About",
                action: Open(ScreenId::About),
            },
            Item::Button {
                label: "Quit",
                action: Quit,
            },
        ],
        ScreenId::MainContinue => &[
            Item::Button {
                label: "Continue",
                action: ContinueGame,
            },
            Item::Button {
                label: "New Game",
                action: StartGame,
            },
            Item::Button {
                label: "Options",
                action: Open(ScreenId::Options),
            },
            Item::Button {
                label: "Choose Game Folder...",
                action: ChooseGameFolder,
            },
            Item::Button {
                label: "About",
                action: Open(ScreenId::About),
            },
            Item::Button {
                label: "Quit",
                action: Quit,
            },
        ],
        ScreenId::About => &[
            Item::Text {
                line: "SS2RS is an unofficial, open-source fan engine for Serious Sam 2.",
            },
            Item::Text {
                line: "It is not affiliated with, endorsed by or sponsored by Croteam or Devolver Digital.",
            },
            Item::Text {
                line: "It contains no game assets or code: you need your own copy of the game.",
            },
            Item::Text {
                line: "\"Serious Sam\" and \"Serious Engine\" are trademarks of their respective owners.",
            },
            Item::Text {
                line: "SS2RS is licensed under the Apache License 2.0. Copyright the SS2RS contributors.",
            },
            Item::Text {
                line: "UI font: Inter Regular, Copyright The Inter Project Authors, SIL Open Font License 1.1.",
            },
            Item::Text {
                line: "Other credits and licences: see the NOTICE and LICENSE files that come with the program.",
            },
            Item::Spacer,
            Item::Button {
                label: "Back",
                action: Back,
            },
        ],
        ScreenId::Options => &[
            Item::Toggle {
                label: "Vsync",
                setting: ToggleSetting::Vsync,
            },
            Item::Toggle {
                label: "Fullscreen",
                setting: ToggleSetting::Fullscreen,
            },
            Item::Slider {
                label: "Master",
                setting: SliderSetting::Master,
            },
            Item::Slider {
                label: "Music",
                setting: SliderSetting::Music,
            },
            Item::Slider {
                label: "SFX",
                setting: SliderSetting::Sfx,
            },
            // T09-192: a different weapon in each hand.
            Item::Toggle {
                label: "Combo weapons",
                setting: ToggleSetting::ComboWeapons,
            },
            // T09-186: the profile option "weapons list".
            Item::Toggle {
                label: "Vertical weapons list",
                setting: ToggleSetting::VerticalWeaponsList,
            },
            Item::Spacer,
            Item::Button {
                label: "Back",
                action: Back,
            },
        ],
        ScreenId::Pause => &[
            Item::Button {
                label: "Resume",
                action: Resume,
            },
            Item::Button {
                label: "Save Game",
                action: SaveGame,
            },
            Item::Button {
                label: "Load Game",
                action: LoadGame,
            },
            Item::Button {
                label: "Options",
                action: Open(ScreenId::Options),
            },
            Item::Button {
                label: "Restart Chapter",
                action: AskRestartChapter,
            },
            Item::Button {
                label: "Quit to Menu",
                action: QuitToMenu,
            },
        ],
        ScreenId::Title => &[
            Item::Button {
                label: "SINGLE PLAYER",
                action: Profiles,
            },
            Item::Button {
                label: "MULTIPLAYER",
                action: Coop,
            },
            Item::Button {
                label: "PLAY DEMOS",
                action: Demos,
            },
            Item::Button {
                label: "OPTIONS",
                action: Open(ScreenId::Options),
            },
            Item::Button {
                label: "PROFILE SETTINGS",
                action: ProfileSettings,
            },
            Item::Button {
                label: "SELECT MOD",
                action: Mods,
            },
            Item::Button {
                label: "EXTRAS",
                action: Extras,
            },
            Item::Button {
                label: "CHOOSE GAME FOLDER",
                action: ChooseGameFolder,
            },
            Item::Button {
                label: "TELEGRAM GROUP",
                action: Group,
            },
            Item::Button {
                label: "WEBSITE",
                action: Website,
            },
            Item::Button {
                label: "ABOUT",
                action: Open(ScreenId::About),
            },
            Item::Button {
                label: "QUIT",
                action: Ask(Question::QuitProgram),
            },
        ],
        ScreenId::SingleNew => &[
            Item::Button {
                label: "NEW GAME",
                action: Open(ScreenId::Difficulty),
            },
            Item::Button {
                label: "LOAD GAME",
                action: LoadGame,
            },
            Item::Button {
                label: "CUSTOM LEVEL",
                action: StartGame,
            },
        ],
        ScreenId::SingleContinue => &[
            Item::Button {
                label: "CONTINUE PLAYING",
                action: ContinueGame,
            },
            Item::Button {
                label: "NEW GAME",
                action: Open(ScreenId::Difficulty),
            },
            Item::Button {
                label: "LOAD GAME",
                action: LoadGame,
            },
            Item::Button {
                label: "CUSTOM LEVEL",
                action: StartGame,
            },
        ],
        ScreenId::Difficulty => &[
            Item::Button {
                label: "TOURIST",
                action: NewCampaign(0),
            },
            Item::Button {
                label: "EASY",
                action: NewCampaign(1),
            },
            Item::Button {
                label: "NORMAL",
                action: NewCampaign(2),
            },
            Item::Button {
                label: "HARD",
                action: NewCampaign(3),
            },
            Item::Button {
                label: "SERIOUS",
                action: NewCampaign(4),
            },
        ],
        ScreenId::PauseOriginal => &[
            Item::Button {
                label: "CONTINUE PLAYING",
                action: Resume,
            },
            Item::Button {
                label: "SAVE GAME",
                action: SaveGame,
            },
            Item::Button {
                label: "LOAD GAME",
                action: LoadGame,
            },
            // The player's own page of settings, as the original's in-game menu has it.
            Item::Button {
                label: "PROFILE SETTINGS",
                action: ProfileSettings,
            },
            Item::Button {
                label: "OPTIONS",
                action: Open(ScreenId::Options),
            },
            Item::Button {
                label: "QUIT",
                action: Ask(Question::LeaveGame),
            },
        ],
        ScreenId::PauseHost => &[
            Item::Button {
                label: "CONTINUE PLAYING",
                action: Resume,
            },
            Item::Button {
                label: "SAVE GAME",
                action: SaveGame,
            },
            Item::Button {
                label: "LOAD GAME",
                action: LoadGame,
            },
            Item::Button {
                label: "PROFILE SETTINGS",
                action: ProfileSettings,
            },
            Item::Button {
                label: "PLAYERS",
                action: Players,
            },
            Item::Button {
                label: "OPTIONS",
                action: Open(ScreenId::Options),
            },
            Item::Button {
                label: "QUIT",
                action: Ask(Question::LeaveGame),
            },
        ],
        ScreenId::PauseServer => &[
            Item::Button {
                label: "CONTINUE PLAYING",
                action: Resume,
            },
            Item::Button {
                label: "PLAYERS",
                action: Players,
            },
            Item::Button {
                label: "RESTART CHAPTER",
                action: AskRestartChapter,
            },
            Item::Button {
                label: "PROFILE SETTINGS",
                action: ProfileSettings,
            },
            Item::Button {
                label: "OPTIONS",
                action: Open(ScreenId::Options),
            },
            Item::Button {
                label: "QUIT",
                action: Ask(Question::LeaveGame),
            },
        ],
        ScreenId::PauseServerLevels => &[
            Item::Button {
                label: "CONTINUE PLAYING",
                action: Resume,
            },
            Item::Button {
                label: "PLAYERS",
                action: Players,
            },
            Item::Button {
                label: "RESTART CHAPTER",
                action: AskRestartChapter,
            },
            Item::Button {
                label: "CHANGE LEVEL",
                action: Levels,
            },
            Item::Button {
                label: "PROFILE SETTINGS",
                action: ProfileSettings,
            },
            Item::Button {
                label: "OPTIONS",
                action: Open(ScreenId::Options),
            },
            Item::Button {
                label: "QUIT",
                action: Ask(Question::LeaveGame),
            },
        ],
        ScreenId::Cheats => &[
            Item::Button {
                label: "GIVE ALL ITEMS",
                action: Cheat(CheatButton::GiveAll),
            },
            Item::Button {
                label: "GOD MODE",
                action: Cheat(CheatButton::God),
            },
            Item::Button {
                label: "KILL ALL ENEMIES",
                action: Cheat(CheatButton::KillAll),
            },
            Item::Button {
                label: "REFRESH HEALTH",
                action: Cheat(CheatButton::Health),
            },
            Item::Button {
                label: "TOGGLE GHOST",
                action: Cheat(CheatButton::Ghost),
            },
        ],
        ScreenId::GameOver => &[
            Item::Button {
                label: "CONTINUE PLAYING",
                action: ContinuePlaying,
            },
            Item::Button {
                label: "RESTART LEVEL",
                action: RestartLevel,
            },
            Item::Button {
                label: "LOAD GAME",
                action: LoadGame,
            },
        ],
    }
}

fn is_pause(screen: ScreenId) -> bool {
    matches!(
        screen,
        ScreenId::Pause
            | ScreenId::PauseOriginal
            | ScreenId::PauseHost
            | ScreenId::PauseServer
            | ScreenId::PauseServerLevels
    )
}

fn is_single(screen: ScreenId) -> bool {
    matches!(screen, ScreenId::SingleNew | ScreenId::SingleContinue)
}

pub(crate) fn focusable(item: &Item) -> bool {
    !matches!(item, Item::Spacer | Item::Text { .. })
}

pub(crate) fn slider_value(s: &Settings, which: SliderSetting) -> f32 {
    match which {
        SliderSetting::Master => s.master_volume,
        SliderSetting::Music => s.music_volume,
        SliderSetting::Sfx => s.sfx_volume,
    }
}

pub(crate) fn set_slider(s: &mut Settings, which: SliderSetting, v: f32) {
    match which {
        SliderSetting::Master => s.master_volume = v,
        SliderSetting::Music => s.music_volume = v,
        SliderSetting::Sfx => s.sfx_volume = v,
    }
}

/// T08-073: this machine's part in a co-op game, which words the pause menu's Quit question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CoopRole {
    /// Single player (or no game).
    #[default]
    None,
    /// Hosting: leaving ends the game for the clients.
    Host,
    /// Connected to a host.
    Client,
}

/// T08-073: the question the pause menu's Quit asks for this role (the original's, in single player).
pub fn leave_question(role: CoopRole) -> Question {
    match role {
        CoopRole::None => Question::LeaveGame,
        CoopRole::Host => Question::LeaveCoopHost,
        CoopRole::Client => Question::LeaveCoopClient,
    }
}

/// The menu state machine. Headless: it only consumes [`UiInput`] and produces [`MenuCommand`]s.
#[derive(Debug, Clone)]
pub struct Menu {
    pub(crate) stack: Vec<ScreenId>,
    pub(crate) focus: usize,
    /// The main menu's focused row when a screen was last opened over it.
    main_focus: usize,
    pub(crate) settings: Settings,
    pub(crate) pressed: Option<usize>,
    /// Whether the main menu offers "Continue".
    can_continue: bool,
    /// Whether the screens are the original's ([`Menu::set_original`]).
    original: bool,
    /// The tabbed options screen the host attached (T04-052); the options screen shows it instead of the built-in rows while there is one.
    pub(crate) options: Option<OptionsPanel>,
    /// The yes/no question over the screen, if one is open (T10-090).
    pub(crate) question: Option<Asked>,
    /// T08-073: the co-op part of this machine (words the Quit question of the pause menu).
    coop_role: CoopRole,
    /// T08-177: this player is on a server, where the players vote.
    votes: bool,
    /// T10-151: and they may vote for another level.
    level_votes: bool,
    /// The level's score is frozen already: "Continue Playing" has nothing left to ask.
    score_frozen: bool,
    /// An automatic save of the campaign is there, which a new game replaces: the new game asks first (T09-912).
    replaces_autosave: bool,
    /// The difficulty the new game that waits for its question was chosen at (T09-912).
    new_game: u8,
    /// With a finger, the first item in view of a list that does not fit ([`crate::finger`], T03-106).
    scroll: usize,
    /// What a finger's drag left of a row.
    pan_rest: f32,
}

/// One step of typing into a text row of the options screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEdit<'a> {
    /// Typed characters.
    Text(&'a str),
    /// Backspace.
    Backspace,
    /// Enter (`true`: keep what was typed) or Esc (`false`).
    Finish(bool),
}

impl Menu {
    /// A menu showing the main screen with the first item focused.
    pub fn new(settings: Settings) -> Menu {
        let mut m = Menu {
            stack: vec![ScreenId::Main],
            focus: 0,
            main_focus: 0,
            settings: settings.clamped(),
            pressed: None,
            can_continue: false,
            original: false,
            options: None,
            question: None,
            coop_role: CoopRole::None,
            votes: false,
            level_votes: false,
            score_frozen: false,
            replaces_autosave: false,
            new_game: 0,
            scroll: 0,
            pan_rest: 0.0,
        };
        m.reset_focus();
        m
    }

    /// Tell the menu whether the level's score is frozen already (the game-over screen's "Continue Playing").
    pub fn set_score_frozen(&mut self, frozen: bool) {
        self.score_frozen = frozen;
    }

    /// Tell the menu whether an automatic save of the campaign is there: a new game, which writes over it, asks first (T09-912).
    pub fn set_replaces_autosave(&mut self, replaces: bool) {
        self.replaces_autosave = replaces;
    }

    /// Whether a new game would replace an automatic save, and so asks first.
    pub fn replaces_autosave(&self) -> bool {
        self.replaces_autosave
    }

    /// Ask "Start a new game?" for a game that was chosen elsewhere (the set-up screen's start), at `difficulty` (an index of
    /// the difficulty screen's rows). A "yes" comes back as [`MenuCommand::NewCampaign`].
    pub fn ask_new_game(&mut self, difficulty: u8) {
        self.new_game = difficulty;
        self.pressed = None;
        self.question = Some(Asked::new(Question::NewGame));
    }

    /// The difficulty in force, by its name in [`Settings::difficulty`]: the difficulty screen opens on it.
    pub fn set_difficulty(&mut self, name: &str) {
        self.settings.difficulty = name.to_string();
    }

    /// T08-073: tell the menu whether this machine hosts or has joined a co-op game.
    pub fn set_coop_role(&mut self, role: CoopRole) {
        self.coop_role = role;
    }

    /// T08-177: whether the pause menu is that of a server's guest.
    pub fn set_votes(&mut self, votes: bool) {
        self.votes = votes;
    }

    /// T10-151: whether the players of that server may vote for another level.
    pub fn set_level_votes(&mut self, votes: bool) {
        self.level_votes = votes;
    }

    /// Show the pause screen (used when the player presses Escape in game).
    pub fn open_pause(&mut self) {
        self.stack = vec![if self.coop_role == CoopRole::Host {
            ScreenId::PauseHost
        } else if self.original && self.votes && self.level_votes {
            ScreenId::PauseServerLevels
        } else if self.original && self.votes {
            ScreenId::PauseServer
        } else if self.original {
            ScreenId::PauseOriginal
        } else {
            ScreenId::Pause
        }];
        self.reset_focus();
    }

    /// Open the cheat panel over the pause menu (the original's F1); `false` on any other screen
    /// and under a question. The host asks only when cheats are allowed.
    pub fn open_cheats(&mut self) -> bool {
        if !is_pause(self.screen()) || self.question.is_some() {
            return false;
        }
        self.pressed = None;
        self.stack.push(ScreenId::Cheats);
        self.reset_focus();
        true
    }

    /// Show the game-over screen (T09-054, used once the session's own `game_over()` is true).
    /// A single top-level screen like [`ScreenId::Main`]/[`ScreenId::About`]: `Back` does
    /// nothing — the player must pick one of its two buttons.
    pub fn open_game_over(&mut self) {
        self.stack = vec![ScreenId::GameOver];
        self.reset_focus();
    }

    /// Show the single player screen (what "Single Player" opens once a profile is chosen, T10-094).
    pub fn open_single(&mut self) {
        self.pressed = None;
        if self.screen() == ScreenId::Title {
            self.main_focus = self.focus;
        }
        let screen = self.single_screen();
        self.stack.push(screen);
        self.reset_focus();
    }

    /// Open the options screen as the "Options" entry does (T10-095: the profile settings open its pages directly): the host answers [`MenuCommand::OpenOptions`] by
    /// building the panel, and Back from the panel returns to the screen below.
    pub fn open_options_screen(&mut self) -> Vec<MenuCommand> {
        self.perform(Action::Open(ScreenId::Options))
    }

    /// Show the main screen.
    pub fn open_main(&mut self) {
        self.stack = vec![self.main_screen()];
        self.reset_focus();
    }

    /// Whether there is a saved game: the main menu then has "Continue" first.
    pub fn set_can_continue(&mut self, can: bool) {
        if self.can_continue == can {
            return;
        }
        let old = self.main_screen();
        self.can_continue = can;
        let single = self.single_screen();
        if let Some(top) = self.stack.iter_mut().find(|s| is_single(**s))
            && *top != single
        {
            *top = single;
            if is_single(self.screen()) {
                self.reset_focus();
            }
        }
        if self.stack.first() == Some(&old) && old != self.main_screen() {
            self.stack[0] = self.main_screen();
            if self.stack.len() == 1 {
                self.reset_focus();
            }
        }
    }

    /// Show the original's screens and flow (main menu, single player, difficulty), for a host that draws them
    /// with [`crate::menu_skin::MenuSkin`]; off, the placeholder's. A change while the main or pause menu is up
    /// shows that menu again; a screen opened over the main menu stays.
    pub fn set_original(&mut self, original: bool) {
        if self.original == original {
            return;
        }
        self.original = original;
        if let Some(panel) = self.options.as_mut() {
            panel.set_original(original);
        }
        match self.stack.first() {
            Some(&screen) if is_pause(screen) => self.open_pause(),
            Some(ScreenId::Main | ScreenId::MainContinue | ScreenId::Title) => {
                self.stack[0] = self.main_screen();
                self.reset_focus();
            }
            _ => {}
        }
    }

    /// Whether the original's screens are shown.
    pub fn is_original(&self) -> bool {
        self.original
    }

    fn single_screen(&self) -> ScreenId {
        if self.can_continue {
            ScreenId::SingleContinue
        } else {
            ScreenId::SingleNew
        }
    }

    fn main_screen(&self) -> ScreenId {
        if self.original {
            ScreenId::Title
        } else if self.can_continue {
            ScreenId::MainContinue
        } else {
            ScreenId::Main
        }
    }

    /// The screen currently shown.
    pub fn screen(&self) -> ScreenId {
        *self.stack.last().expect("menu stack is never empty")
    }

    /// The first item in view when a finger's rows do not all fit.
    pub(crate) fn scroll(&self) -> usize {
        self.scroll
    }

    /// Whether the items are a list that a finger can drag: they do not all fit at the size a finger needs.
    pub fn scrollable(&self) -> bool {
        if self.shows_options_panel() {
            return self.options.as_ref().is_some_and(OptionsPanel::scrollable);
        }
        self.question.is_none()
            && self.original
            && crate::menu_skin::finger_window(self.screen()).is_some()
    }

    /// Scroll by a finger dragging the items: they follow it, `canvas_dy` canvas units down when positive.
    pub fn pan(&mut self, canvas_dy: f32) {
        if self.shows_options_panel() {
            if let Some(panel) = self.options.as_mut() {
                panel.pan(canvas_dy);
            }
            return;
        }
        let Some(stack) = crate::menu_skin::finger_stack(self.screen()) else {
            return;
        };
        if !self.scrollable() || !canvas_dy.is_finite() {
            return;
        }
        self.pan_rest -= canvas_dy / stack.pitch;
        let rows = self.pan_rest.trunc();
        self.pan_rest -= rows;
        let most = stack.count.saturating_sub(stack.rows) as isize;
        self.scroll = (self.scroll as isize + rows as isize).clamp(0, most) as usize;
    }

    /// Keep the focused item in view of a list that scrolls.
    fn follow_focus(&mut self) {
        let Some((rows, count)) = crate::menu_skin::finger_window(self.screen()) else {
            self.scroll = 0;
            return;
        };
        if self.focus < self.scroll {
            self.scroll = self.focus;
        } else if self.focus >= self.scroll + rows {
            self.scroll = self.focus + 1 - rows;
        }
        self.scroll = self.scroll.min(count - rows);
    }

    /// Index (into the screen's items) of the focused item.
    pub fn focused(&self) -> Option<usize> {
        items(self.screen())
            .get(self.focus)
            .filter(|i| focusable(i))
            .map(|_| self.focus)
    }

    /// Current settings as modified through the menu.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Attach the tabbed options screen (see [`MenuCommand::OpenOptions`]): the options screen shows and handles it until the menu leaves the options screen
    /// and opens it again.
    pub fn set_options_panel(&mut self, mut panel: OptionsPanel) {
        panel.set_original(self.original);
        self.options = Some(panel);
    }

    /// [`Menu::set_options_panel`] for a panel built again while the player is on the options screen (the language changed): it stands where the old one
    /// stood (`OptionsPanel::take_place_of`). Nothing is attached before it, so it is only attached.
    pub fn replace_options_panel(&mut self, mut panel: OptionsPanel) {
        if let Some(old) = &self.options {
            panel.take_place_of(old);
        }
        self.set_options_panel(panel);
    }

    /// The attached options panel while the options screen shows it (for the skin that draws it, `crate::menu_skin::MenuSkin`).
    pub fn options_panel(&self) -> Option<&OptionsPanel> {
        self.options.as_ref().filter(|_| self.shows_options_panel())
    }

    /// The settings screen of the attached options panel, if there is one: its applied values are what the game uses.
    pub fn options_screen(&self) -> Option<&crate::settings_model::SettingsScreen> {
        self.options.as_ref().map(OptionsPanel::screen)
    }

    /// A setting was changed somewhere else (the developer console): show `text` in row `id` of an attached options
    /// screen, as applied. Without a screen, such a row or while a confirmation is open, nothing happens.
    pub fn load_option(&mut self, id: &str, text: &str) {
        if let Some(panel) = &mut self.options {
            panel.load(id, text);
        }
    }

    /// Whether the options screen waits for a key or mouse button to rebind (`OptionsPanel::capturing`): the host then gives every key to
    /// [`Menu::options_capture`] instead of [`Menu::handle`].
    pub fn options_capturing(&self) -> bool {
        self.shows_options_panel()
            && self
                .options
                .as_ref()
                .is_some_and(|p| p.capturing().is_some() || p.editing().is_some())
    }

    /// A side action of the button bar ([`Side`]): on the difficulty screen the first opens the set-up, on a row of keys or
    /// of pad buttons of the options screen it takes the row's bindings away.
    pub fn side(&mut self, side: Side) -> Vec<MenuCommand> {
        if side != Side::First || self.question.is_some() {
            return Vec::new();
        }
        if self.shows_options_panel() {
            let cleared = self.options.as_mut().map(OptionsPanel::clear_focused);
            return match cleared {
                Some(outcome) if outcome.applied => vec![MenuCommand::OptionsApplied],
                _ => Vec::new(),
            };
        }
        if self.screen() == ScreenId::Difficulty {
            return vec![MenuCommand::OpenSetup];
        }
        Vec::new()
    }

    /// The id of the key row of the options screen that waits for something to bind.
    pub fn options_capturing_row(&self) -> Option<&str> {
        self.options
            .as_ref()
            .filter(|_| self.shows_options_panel())
            .and_then(|p| p.capturing())
    }

    /// Whether the options screen waits for typed text (a text row, `OptionsPanel::editing`) rather than a key to bind.
    pub fn options_typing(&self) -> bool {
        self.shows_options_panel() && self.options.as_ref().is_some_and(|p| p.editing().is_some())
    }

    /// Whether the player is dragging a slider of the options page.
    pub fn options_dragging(&self) -> bool {
        self.shows_options_panel() && self.options.as_ref().is_some_and(|p| p.is_dragging())
    }

    /// Typed text, Backspace, Enter (`keep`) or Esc while [`Menu::options_typing`].
    pub fn options_edit(&mut self, edit: TextEdit<'_>) -> Vec<MenuCommand> {
        let Some(panel) = self.options.as_mut() else {
            return Vec::new();
        };
        let outcome = match edit {
            TextEdit::Text(t) => {
                panel.edit_text(t);
                return Vec::new();
            }
            TextEdit::Backspace => {
                panel.edit_backspace();
                return Vec::new();
            }
            TextEdit::Finish(keep) => panel.edit_finish(keep),
        };
        if outcome.applied {
            vec![MenuCommand::OptionsApplied]
        } else {
            Vec::new()
        }
    }

    /// The key or button `name` was pressed while [`Menu::options_capturing`] (`None`: Esc, nothing changes; `clear`: Delete, the row loses its keys).
    pub fn options_capture(&mut self, name: Option<&str>, clear: bool) -> Vec<MenuCommand> {
        let Some(panel) = self.options.as_mut() else {
            return Vec::new();
        };
        let outcome = if clear {
            panel.capture_clear()
        } else {
            panel.capture(name)
        };
        if outcome.applied {
            vec![MenuCommand::OptionsApplied]
        } else {
            Vec::new()
        }
    }

    /// The answer to [`MenuCommand::AutoDetectQuality`]: the quality preset the test chose.
    pub fn options_auto_detect(&mut self, value: &str) -> Vec<MenuCommand> {
        let applied = self
            .options
            .as_mut()
            .is_some_and(|panel| panel.apply_auto_detect(value).applied);
        if applied {
            vec![MenuCommand::OptionsApplied]
        } else {
            Vec::new()
        }
    }

    /// Whether the options screen shows the attached panel (so it is the panel that takes input and draws).
    pub fn shows_options_panel(&self) -> bool {
        self.screen() == ScreenId::Options && self.options.is_some()
    }

    /// Advance the clock to `now` seconds (any steady source): the countdown of a changed window mode or resolution runs out and puts the old values back.
    pub fn tick(&mut self, now: f32) -> Vec<MenuCommand> {
        if self.options.as_mut().is_some_and(|panel| panel.tick(now)) {
            vec![MenuCommand::OptionsApplied]
        } else {
            Vec::new()
        }
    }

    /// The yes/no question over the screen, for the skin that draws it (T10-090).
    pub fn question(&self) -> Option<QuestionView> {
        self.question.as_ref().map(Asked::view)
    }

    /// Ask the player something of the host's own over the screen (T12-029), unless a question is open already. A "yes" comes back as
    /// the question's [`MenuCommand`].
    pub fn ask(&mut self, question: Question) {
        if self.question.is_none() {
            self.pressed = None;
            self.question = Some(Asked::new(question));
        }
    }

    /// Which button of an open question has the focus: `Some(true)` is "yes". For the sound of moving between them.
    pub fn question_focus(&self) -> Option<bool> {
        self.question
            .as_ref()
            .map(Asked::yes_focused)
            .or_else(|| self.options_panel().and_then(OptionsPanel::question_focus))
    }

    /// Feed one input event; returns what the app must do.
    pub fn handle(&mut self, input: UiInput) -> Vec<MenuCommand> {
        if let Some(asked) = self.question.as_mut() {
            let question = asked.question;
            return match asked.handle(input) {
                Answer::Open => Vec::new(),
                Answer::No => {
                    self.question = None;
                    Vec::new()
                }
                Answer::Yes => {
                    self.question = None;
                    match question {
                        Question::QuitProgram => self.perform(Action::Quit),
                        Question::RestartChapter => vec![MenuCommand::RestartChapter],
                        Question::RestartLevel => vec![MenuCommand::RestartLevel],
                        Question::NewGame => vec![MenuCommand::NewCampaign(self.new_game)],
                        Question::ContinuePlaying => vec![MenuCommand::ContinuePlaying],
                        Question::UpdateGame | Question::UpdateGameOnPhone => {
                            vec![MenuCommand::UpdateGame]
                        }
                        Question::RestartProgram => vec![MenuCommand::RestartProgram],
                        Question::LeaveGame
                        | Question::LeaveCoopClient
                        | Question::LeaveCoopHost => self.perform(Action::QuitToMenu),
                        // The options panel asks these itself; the menu never holds them.
                        Question::ApplyChanges
                        | Question::ApplySettings
                        | Question::RestoreDefaults => Vec::new(),
                        // Asked by the profile screen, which answers it itself.
                        Question::DeleteProfile => Vec::new(),
                    }
                }
            };
        }
        if self.shows_options_panel() {
            return self.handle_options_panel(input);
        }
        match input {
            UiInput::Nav(n) => self.handle_nav(n),
            UiInput::PointerMoved(_) | UiInput::PointerPressed(_) | UiInput::PointerReleased(_) => {
                self.handle_pointer(input)
            }
        }
    }

    fn handle_options_panel(&mut self, input: UiInput) -> Vec<MenuCommand> {
        let Some(panel) = self.options.as_mut() else {
            return Vec::new();
        };
        let outcome = panel.handle(input);
        let mut commands = Vec::new();
        if outcome.applied {
            commands.push(MenuCommand::OptionsApplied);
        }
        if outcome.auto_detect {
            commands.push(MenuCommand::AutoDetectQuality);
        }
        if outcome.host_button {
            commands.push(MenuCommand::ArrangeTouch);
        }
        if outcome.close {
            commands.extend(self.go_back());
        }
        commands
    }

    fn reset_focus(&mut self) {
        self.pressed = None;
        self.question = None;
        self.focus = if self.screen() == ScreenId::Difficulty {
            // As the original: the button of the stored difficulty, Normal without a known one.
            let stored = &self.settings.difficulty;
            (ss2_core::settings::DIFFICULTY_NAMES.iter())
                .position(|n| n.eq_ignore_ascii_case(stored))
                .unwrap_or(2)
        } else {
            items(self.screen()).iter().position(focusable).unwrap_or(0)
        };
        self.scroll = 0;
        self.pan_rest = 0.0;
        self.follow_focus();
    }

    fn handle_nav(&mut self, n: NavInput) -> Vec<MenuCommand> {
        match n {
            NavInput::Up | NavInput::Down => self.move_focus(n),
            // A slider takes left and right itself, also at its ends.
            NavInput::Left | NavInput::Right
                if matches!(
                    items(self.screen()).get(self.focus),
                    Some(Item::Slider { .. })
                ) =>
            {
                return self.adjust_slider(if n == NavInput::Left { -1 } else { 1 });
            }
            NavInput::Left | NavInput::Right => self.move_focus(n),
            NavInput::Activate => return self.activate(),
            NavInput::Back => return self.go_back(),
        }
        Vec::new()
    }

    fn move_focus(&mut self, dir: NavInput) {
        let list = items(self.screen());
        // A list a finger scrolls has items out of sight, which the pointer areas cannot lead to: it goes by the order of
        // its items (one column, top to bottom).
        if crate::menu_skin::finger_window(self.screen()).is_some()
            && matches!(dir, NavInput::Up | NavInput::Down)
        {
            let step = if dir == NavInput::Down {
                1
            } else {
                list.len() - 1
            };
            let mut to = self.focus;
            for _ in 0..list.len() {
                to = (to + step) % list.len();
                if focusable(&list[to]) {
                    self.focus = to;
                    self.follow_focus();
                    break;
                }
            }
            return;
        }
        let rects = self.item_rects();
        if let Some(to) = crate::nav::neighbour(&rects, |i| focusable(&list[i]), self.focus, dir) {
            self.focus = to;
            self.follow_focus();
        }
    }

    fn adjust_slider(&mut self, dir: i32) -> Vec<MenuCommand> {
        let Some(Item::Slider { setting, .. }) = items(self.screen()).get(self.focus).copied()
        else {
            return Vec::new();
        };
        let old = (slider_value(&self.settings, setting) / STEP).round() as i32;
        let new = (old + dir).clamp(0, MAX_STEPS);
        if new == old {
            return Vec::new();
        }
        set_slider(&mut self.settings, setting, new as f32 * STEP);
        vec![MenuCommand::SettingsChanged(self.settings.clone())]
    }

    pub(crate) fn activate(&mut self) -> Vec<MenuCommand> {
        match items(self.screen()).get(self.focus).copied() {
            Some(Item::Button { action, .. }) => self.perform(action),
            Some(Item::Toggle { setting, .. }) => {
                match setting {
                    ToggleSetting::Vsync => self.settings.vsync = !self.settings.vsync,
                    ToggleSetting::Fullscreen => {
                        self.settings.fullscreen = !self.settings.fullscreen
                    }
                    ToggleSetting::ComboWeapons => {
                        self.settings.combo_weapons = !self.settings.combo_weapons
                    }
                    ToggleSetting::VerticalWeaponsList => {
                        self.settings.vertical_weapons_list = !self.settings.vertical_weapons_list
                    }
                }
                vec![MenuCommand::SettingsChanged(self.settings.clone())]
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn perform(&mut self, action: Action) -> Vec<MenuCommand> {
        match action {
            Action::StartGame => vec![MenuCommand::StartGame],
            Action::ContinueGame => vec![MenuCommand::ContinueGame],
            Action::SaveGame => vec![MenuCommand::SaveGame],
            Action::LoadGame => vec![MenuCommand::LoadGame],
            Action::Resume => vec![MenuCommand::Resume],
            Action::Quit => vec![MenuCommand::Quit],
            Action::ChooseGameFolder => vec![MenuCommand::ChooseGameFolder],
            // The original asks first, in a single player whose score still counts.
            Action::ContinuePlaying => {
                if self.score_frozen || self.coop_role != CoopRole::None {
                    return vec![MenuCommand::ContinuePlaying];
                }
                self.pressed = None;
                self.question = Some(Asked::new(Question::ContinuePlaying));
                Vec::new()
            }
            // T09-912: the original asks first. A co-op client has nothing to restart: the app tells it so.
            Action::RestartLevel => {
                if self.coop_role == CoopRole::Client {
                    return vec![MenuCommand::RestartLevel];
                }
                self.pressed = None;
                self.question = Some(Asked::new(Question::RestartLevel));
                Vec::new()
            }
            Action::AskRestartChapter => {
                // Only the host decides a restart in a co-op game (T09-241); a client is not asked, the app tells it so (T09-913).
                if self.coop_role == CoopRole::Client {
                    return vec![MenuCommand::RestartChapter];
                }
                self.pressed = None;
                self.question = Some(Asked::new(Question::RestartChapter));
                Vec::new()
            }
            Action::NewCampaign(difficulty) => {
                if self.replaces_autosave {
                    self.ask_new_game(difficulty);
                    return Vec::new();
                }
                vec![MenuCommand::NewCampaign(difficulty)]
            }
            Action::QuitToMenu => {
                self.open_main();
                vec![MenuCommand::QuitToMenu]
            }
            Action::Open(screen) => {
                let screen = if is_single(screen) {
                    self.single_screen()
                } else {
                    screen
                };
                if self.screen() == ScreenId::Title {
                    self.main_focus = self.focus;
                }
                self.stack.push(screen);
                self.reset_focus();
                if screen == ScreenId::Options {
                    // A panel from an earlier visit is stale: the host builds a new one from what is in force now.
                    self.options = None;
                    return vec![MenuCommand::OpenOptions];
                }
                Vec::new()
            }
            Action::Profiles => vec![MenuCommand::OpenProfiles],
            Action::ProfileSettings => vec![MenuCommand::OpenProfileSettings],
            Action::Coop => vec![MenuCommand::OpenCoop],
            Action::Demos => vec![MenuCommand::OpenDemos],
            Action::Extras => vec![MenuCommand::OpenExtras],
            Action::Mods => vec![MenuCommand::OpenMods],
            Action::Group => vec![MenuCommand::OpenGroup],
            Action::Website => vec![MenuCommand::OpenWebsite],
            Action::Players => vec![MenuCommand::OpenPlayers],
            Action::Levels => vec![MenuCommand::OpenLevelVote],
            Action::Ask(question) => {
                self.pressed = None;
                let question = if question == Question::LeaveGame {
                    leave_question(self.coop_role)
                } else {
                    question
                };
                self.question = Some(Asked::new(question));
                Vec::new()
            }
            // The panel closes on every button, as the original's does.
            Action::Cheat(button) => {
                let _ = self.go_back();
                vec![MenuCommand::Cheat(button)]
            }
            Action::Back => self.go_back(),
        }
    }

    fn go_back(&mut self) -> Vec<MenuCommand> {
        if self.stack.len() > 1 {
            self.stack.pop();
            self.reset_focus();
            // The original's main menu sets the focus only when it is made: it keeps the row it was left on.
            // The other screens choose theirs each time they come back.
            if self.screen() == ScreenId::Title
                && items(self.screen())
                    .get(self.main_focus)
                    .is_some_and(focusable)
            {
                self.focus = self.main_focus;
                self.follow_focus();
            }
            Vec::new()
        } else if is_pause(self.screen()) {
            vec![MenuCommand::Resume]
        } else {
            if crate::finger::on() {
                self.back_at_the_main_menu();
            }
            Vec::new()
        }
    }

    /// T03-143: the system's Back button is the phone's only way out of a game that has no Back of its own at the main menu. Where
    /// the original's Escape does nothing, a finger's Back walks to "Quit" (in view, so the player sees it), and from there asks
    /// the question the Quit row asks. So Back twice and a "yes" leave the game, and nothing quits without a visible step.
    fn back_at_the_main_menu(&mut self) {
        let screen = self.screen();
        if !matches!(
            screen,
            ScreenId::Main | ScreenId::MainContinue | ScreenId::Title
        ) {
            return;
        }
        let quit = items(screen).iter().position(|item| {
            matches!(
                item,
                Item::Button {
                    action: Action::Quit | Action::Ask(Question::QuitProgram),
                    ..
                }
            )
        });
        let Some(quit) = quit else {
            return;
        };
        self.pressed = None;
        if self.focus == quit {
            self.question = Some(Asked::new(Question::QuitProgram));
        } else {
            self.focus = quit;
            self.follow_focus();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_core::input::NavInput;
    use ss2_core::settings::Settings;

    #[test]
    fn the_main_menu_keeps_its_row_after_a_screen_over_it() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        m.perform(Action::Open(ScreenId::About));
        nav(&mut m, NavInput::Back);
        assert_eq!(m.focused(), Some(0));
        nav(&mut m, NavInput::Down);
        nav(&mut m, NavInput::Down);
        assert_eq!(m.focused(), Some(2), "Options");
        nav(&mut m, NavInput::Activate);
        nav(&mut m, NavInput::Back);
        assert_eq!(m.screen(), ScreenId::Title);
        assert_eq!(m.focused(), Some(2));
    }

    /// T03-106: with a finger the title shows five lines; a pad or keys (or a drag) still reach the others, and the focus
    /// is never on a line out of sight.
    #[test]
    fn with_a_finger_the_title_scrolls_to_what_the_focus_or_a_drag_reaches() {
        crate::finger::with_press(Some(116.6), || {
            let mut m = Menu::new(Settings::default());
            m.set_original(true);
            let count = m.item_rects().len();
            assert_eq!(count, 12);
            let seen = |m: &Menu| m.item_rects().iter().filter(|r| r.h > 1.0).count();
            assert_eq!(seen(&m), 5, "five lines in view");
            assert!(m.scrollable());
            // Up from the first line is the last, and it is in view.
            nav(&mut m, NavInput::Up);
            assert_eq!(m.focused(), Some(11), "QUIT");
            assert!(m.item_rects()[11].h > 1.0);
            // Down all the way round: every line is focused once, each one in view when it is.
            for i in 0..count {
                nav(&mut m, NavInput::Down);
                let at = m.focused().unwrap();
                assert_eq!(at, i, "in order");
                assert!(m.item_rects()[at].h >= 116.0, "line {at} is in view");
            }
            // A drag moves the lines with the finger: the focus stays inside the view.
            m.pan(-3.0 * 116.6);
            assert!(m.scroll() >= 2, "{}", m.scroll());
            m.pan(10.0 * 116.6);
            assert_eq!(m.scroll(), 0);
        });
        // Without a finger nothing scrolls.
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        assert!(!m.scrollable());
        m.pan(-300.0);
        assert_eq!(m.scroll(), 0);
    }

    #[test]
    fn a_screen_over_the_main_menu_stays_when_the_original_screens_come_back() {
        let mut m = Menu::new(Settings::default());
        m.open_main();
        m.open_single();
        m.set_original(true);
        assert_eq!(m.screen(), ScreenId::SingleNew);
        nav(&mut m, NavInput::Back);
        assert_eq!(m.screen(), ScreenId::Title);
    }

    /// T10-224: the single player screen is opened by the app, once it knows the profile, and not by its row.
    #[test]
    fn back_from_single_player_is_on_its_row_after_a_visit_elsewhere() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        for _ in 0..3 {
            nav(&mut m, NavInput::Down);
        }
        nav(&mut m, NavInput::Activate);
        nav(&mut m, NavInput::Back);
        assert_eq!(m.focused(), Some(3), "the row it was left on");
        for _ in 0..3 {
            nav(&mut m, NavInput::Up);
        }
        m.open_single();
        nav(&mut m, NavInput::Back);
        assert_eq!(m.focused(), Some(0), "SINGLE PLAYER");
    }

    #[test]
    fn the_single_player_screen_offers_loading_without_a_game_to_continue() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        m.open_single();
        assert_eq!(m.screen(), ScreenId::SingleNew);
        assert_eq!(m.focused(), Some(0), "New Game");
        nav(&mut m, NavInput::Down);
        assert_eq!(nav(&mut m, NavInput::Activate), vec![MenuCommand::LoadGame]);
    }

    #[test]
    fn continuing_without_lives_asks_until_the_score_is_frozen() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        m.open_game_over();
        assert!(nav(&mut m, NavInput::Activate).is_empty());
        assert_eq!(
            m.question().map(|q| q.lines),
            Some(Question::ContinuePlaying.lines())
        );
        // "No" has the focus.
        assert!(nav(&mut m, NavInput::Activate).is_empty());
        assert!(m.question().is_none());
        nav(&mut m, NavInput::Activate);
        nav(&mut m, NavInput::Left);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::ContinuePlaying]
        );
        m.set_score_frozen(true);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::ContinuePlaying]
        );
    }

    #[test]
    fn the_difficulty_screen_opens_on_the_stored_difficulty() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        m.set_difficulty("serious");
        m.perform(Action::Open(ScreenId::Difficulty));
        assert_eq!(m.focused(), Some(4));
        m.go_back();
        m.set_difficulty("tourist");
        m.perform(Action::Open(ScreenId::Difficulty));
        assert_eq!(m.focused(), Some(0));
    }

    fn nav(m: &mut Menu, i: NavInput) -> Vec<MenuCommand> {
        m.handle(UiInput::Nav(i))
    }
    fn nav_n(m: &mut Menu, i: NavInput, n: usize) {
        for _ in 0..n {
            nav(m, i);
        }
    }
    fn to_options(m: &mut Menu) {
        nav(m, NavInput::Down);
        nav(m, NavInput::Activate);
        assert_eq!(m.screen(), ScreenId::Options);
    }
    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn starts_on_main_with_first_item_focused() {
        let m = Menu::new(Settings::default());
        assert_eq!(m.screen(), ScreenId::Main);
        assert_eq!(m.focused(), Some(0));
    }

    #[test]
    fn down_up_wrap_around() {
        let mut m = Menu::new(Settings::default());
        nav(&mut m, NavInput::Up);
        assert_eq!(m.focused(), Some(4), "Up from the first item wraps to Quit");
        nav(&mut m, NavInput::Down);
        assert_eq!(m.focused(), Some(0));
    }

    #[test]
    fn spacer_is_skipped_by_focus() {
        let mut m = Menu::new(Settings::default());
        to_options(&mut m);
        nav_n(&mut m, NavInput::Down, 6); // Vsync -> Fullscreen -> Master -> Music -> SFX -> Combo -> Weapons list
        assert_eq!(m.focused(), Some(6));
        nav(&mut m, NavInput::Down); // skips the spacer at index 7
        assert_eq!(m.focused(), Some(8));
    }

    #[test]
    fn the_weapons_list_row_flips_the_option() {
        let mut m = Menu::new(Settings::default());
        to_options(&mut m);
        nav_n(&mut m, NavInput::Down, 6);
        assert!(matches!(
            items(ScreenId::Options)[6],
            Item::Toggle {
                label: "Vertical weapons list",
                ..
            }
        ));
        assert!(!m.settings().vertical_weapons_list);
        nav(&mut m, NavInput::Activate);
        assert!(m.settings().vertical_weapons_list);
    }

    #[test]
    fn the_combo_weapons_row_flips_the_option() {
        let mut m = Menu::new(Settings::default());
        to_options(&mut m);
        nav_n(&mut m, NavInput::Down, 5);
        assert!(matches!(
            items(ScreenId::Options)[5],
            Item::Toggle {
                label: "Combo weapons",
                ..
            }
        ));
        assert!(m.settings().combo_weapons, "on by default");
        let cmds = nav(&mut m, NavInput::Activate);
        assert!(!m.settings().combo_weapons);
        assert_eq!(
            cmds,
            vec![MenuCommand::SettingsChanged(m.settings().clone())]
        );
    }

    #[test]
    fn activate_new_game_emits_start_game() {
        let mut m = Menu::new(Settings::default());
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::StartGame]
        );
    }

    #[test]
    fn choose_game_folder_is_on_the_main_menu_and_emits_its_command() {
        let mut m = Menu::new(Settings::default());
        nav_n(&mut m, NavInput::Down, 2); // New Game -> Options -> Choose Game Folder...
        assert!(matches!(
            items(ScreenId::Main)[2],
            Item::Button {
                label: "Choose Game Folder...",
                ..
            }
        ));
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::ChooseGameFolder]
        );
        assert_eq!(m.screen(), ScreenId::Main, "the app shows the wizard");
    }

    #[test]
    fn activate_options_opens_options_and_back_returns_to_main() {
        let mut m = Menu::new(Settings::default());
        to_options(&mut m);
        assert!(nav(&mut m, NavInput::Back).is_empty());
        assert_eq!(m.screen(), ScreenId::Main);
    }

    #[test]
    fn back_on_main_emits_nothing() {
        let mut m = Menu::new(Settings::default());
        assert!(nav(&mut m, NavInput::Back).is_empty());
        assert_eq!(m.screen(), ScreenId::Main);
    }

    #[test]
    fn continue_is_offered_only_with_a_saved_game() {
        let mut m = Menu::new(Settings::default());
        m.set_can_continue(true);
        assert_eq!(m.screen(), ScreenId::MainContinue);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::ContinueGame]
        );
        m.set_can_continue(false);
        assert_eq!(m.screen(), ScreenId::Main);
    }

    #[test]
    fn the_pause_menu_saves_and_loads() {
        for (downs, command) in [(1, MenuCommand::SaveGame), (2, MenuCommand::LoadGame)] {
            let mut m = Menu::new(Settings::default());
            m.open_pause();
            nav_n(&mut m, NavInput::Down, downs);
            assert_eq!(nav(&mut m, NavInput::Activate), vec![command]);
        }
    }

    #[test]
    fn back_on_pause_emits_resume() {
        let mut m = Menu::new(Settings::default());
        m.open_pause();
        assert_eq!(m.screen(), ScreenId::Pause);
        assert_eq!(nav(&mut m, NavInput::Back), vec![MenuCommand::Resume]);
    }

    #[test]
    fn toggle_vsync_flips_and_emits_settings_changed() {
        let mut m = Menu::new(Settings::default());
        to_options(&mut m);
        let cmds = nav(&mut m, NavInput::Activate);
        assert!(!m.settings().vsync);
        assert_eq!(
            cmds,
            vec![MenuCommand::SettingsChanged(m.settings().clone())]
        );
    }

    #[test]
    fn slider_right_adds_step_and_emits() {
        let mut m = Menu::new(Settings::default());
        to_options(&mut m);
        nav_n(&mut m, NavInput::Down, 2); // Master
        let cmds = nav(&mut m, NavInput::Right);
        assert!(approx(m.settings().master_volume, 0.85));
        assert_eq!(
            cmds,
            vec![MenuCommand::SettingsChanged(m.settings().clone())]
        );
    }

    #[test]
    fn slider_clamps_at_one_without_emitting() {
        let mut m = Menu::new(Settings {
            master_volume: 1.0,
            ..Settings::default()
        });
        to_options(&mut m);
        nav_n(&mut m, NavInput::Down, 2);
        assert!(nav(&mut m, NavInput::Right).is_empty());
        assert_eq!(m.settings().master_volume, 1.0);
    }

    #[test]
    fn slider_left_clamps_at_zero() {
        let mut m = Menu::new(Settings {
            master_volume: 0.0,
            ..Settings::default()
        });
        to_options(&mut m);
        nav_n(&mut m, NavInput::Down, 2);
        assert!(nav(&mut m, NavInput::Left).is_empty());
        assert_eq!(m.settings().master_volume, 0.0);
    }

    #[test]
    fn quit_to_menu_from_pause_emits_quit_to_menu_and_shows_main() {
        let mut m = Menu::new(Settings::default());
        m.open_pause();
        nav_n(&mut m, NavInput::Down, 5); // Resume, Save, Load, Options, Restart, then Quit to Menu
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::QuitToMenu]
        );
        assert_eq!(m.screen(), ScreenId::Main);
    }

    #[test]
    fn options_from_pause_returns_to_pause() {
        let mut m = Menu::new(Settings::default());
        m.open_pause();
        nav_n(&mut m, NavInput::Down, 3);
        nav(&mut m, NavInput::Activate);
        assert_eq!(m.screen(), ScreenId::Options);
        nav(&mut m, NavInput::Back);
        assert_eq!(m.screen(), ScreenId::Pause);
    }

    // T09-054: the game-over screen.

    #[test]
    fn open_game_over_shows_the_screen_with_continue_playing_focused() {
        let mut m = Menu::new(Settings::default());
        m.open_pause(); // any prior screen; open_game_over must replace the whole stack.
        m.open_game_over();
        assert_eq!(m.screen(), ScreenId::GameOver);
        assert_eq!(m.focused(), Some(0));
        assert!(matches!(
            items(ScreenId::GameOver)[0],
            Item::Button {
                label: "CONTINUE PLAYING",
                ..
            }
        ));
    }

    #[test]
    fn continue_playing_emits_its_command() {
        let mut m = Menu::new(Settings::default());
        m.set_score_frozen(true);
        m.open_game_over();
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::ContinuePlaying]
        );
    }

    #[test]
    fn restart_level_emits_its_command() {
        let mut m = Menu::new(Settings::default());
        m.open_game_over();
        nav(&mut m, NavInput::Down); // Continue Playing -> Restart Level
        assert!(matches!(
            items(ScreenId::GameOver)[1],
            Item::Button {
                label: "RESTART LEVEL",
                ..
            }
        ));
        // T09-912: it asks first, on "No"; only "yes" restarts.
        assert!(nav(&mut m, NavInput::Activate).is_empty());
        assert_eq!(
            m.question().map(|q| q.lines),
            Some(Question::RestartLevel.lines())
        );
        assert!(nav(&mut m, NavInput::Back).is_empty(), "Back is swallowed");
        assert!(nav(&mut m, NavInput::Activate).is_empty());
        assert!(m.question().is_none(), "cancelled");
        nav(&mut m, NavInput::Activate);
        nav(&mut m, NavInput::Left);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::RestartLevel]
        );
    }

    #[test]
    fn a_co_op_client_s_restart_level_asks_nothing() {
        let mut m = Menu::new(Settings::default());
        m.open_game_over();
        m.set_coop_role(CoopRole::Client);
        nav(&mut m, NavInput::Down);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::RestartLevel]
        );
        assert!(m.question().is_none());
    }

    fn to_difficulty(m: &mut Menu) {
        m.set_can_continue(true);
        // "New Game" is the second row of the single player screen.
        m.open_single();
        nav(m, NavInput::Down);
        assert!(nav(m, NavInput::Activate).is_empty());
        assert_eq!(m.screen(), ScreenId::Difficulty);
    }

    /// T09-912: a new game over an automatic save asks first and starts only on "yes"; without a save it starts at once.
    #[test]
    fn a_new_game_over_an_automatic_save_asks_first() {
        let mut m = Menu::new(Settings::default());
        to_difficulty(&mut m);
        // Without an automatic save: the difficulty screen opens on Normal and a game starts at once.
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::NewCampaign(2)]
        );

        let mut m = Menu::new(Settings::default());
        to_difficulty(&mut m);
        m.set_replaces_autosave(true);
        nav(&mut m, NavInput::Down);
        assert!(nav(&mut m, NavInput::Activate).is_empty(), "asks first");
        assert_eq!(
            m.question().map(|q| q.lines),
            Some(Question::NewGame.lines())
        );
        // It opens on "No"; Back is swallowed; Enter cancels and the difficulty screen stays.
        assert!(nav(&mut m, NavInput::Back).is_empty());
        assert!(m.question().is_some());
        assert!(nav(&mut m, NavInput::Activate).is_empty());
        assert!(m.question().is_none());
        assert_eq!(m.screen(), ScreenId::Difficulty);
        // "Yes" starts it, at the difficulty chosen.
        nav(&mut m, NavInput::Activate);
        nav(&mut m, NavInput::Left);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::NewCampaign(3)]
        );
    }

    #[test]
    fn a_new_game_chosen_on_the_set_up_screen_asks_too() {
        let mut m = Menu::new(Settings::default());
        m.ask_new_game(4);
        nav(&mut m, NavInput::Left);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::NewCampaign(4)]
        );
    }

    #[test]
    fn back_on_game_over_emits_nothing_and_stays() {
        let mut m = Menu::new(Settings::default());
        m.open_game_over();
        assert!(nav(&mut m, NavInput::Back).is_empty());
        assert_eq!(m.screen(), ScreenId::GameOver);
    }

    #[test]
    fn leave_question_follows_the_co_op_role() {
        assert_eq!(leave_question(CoopRole::None), Question::LeaveGame);
        assert_eq!(leave_question(CoopRole::Client), Question::LeaveCoopClient);
        assert_eq!(leave_question(CoopRole::Host), Question::LeaveCoopHost);
    }

    /// A row added to the in-game menu belongs in the host's too.
    #[test]
    fn a_host_s_pause_menu_is_the_in_game_menu_and_the_players() {
        let players = |i: &&Item| {
            matches!(
                i,
                Item::Button {
                    action: Action::Players,
                    ..
                }
            )
        };
        let host = items(ScreenId::PauseHost);
        assert_eq!(host.iter().filter(players).count(), 1);
        let rest: Vec<&Item> = host.iter().filter(|i| !players(i)).collect();
        let own: Vec<&Item> = items(ScreenId::PauseOriginal).iter().collect();
        assert_eq!(rest, own);
    }

    #[test]
    fn only_a_host_s_pause_menu_has_the_players() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        for (role, screen) in [
            (CoopRole::None, ScreenId::PauseOriginal),
            (CoopRole::Client, ScreenId::PauseOriginal),
            (CoopRole::Host, ScreenId::PauseHost),
        ] {
            m.set_coop_role(role);
            m.open_pause();
            assert_eq!(m.screen(), screen);
        }
        nav_n(&mut m, NavInput::Down, 4);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::OpenPlayers]
        );
        assert_eq!(nav(&mut m, NavInput::Back), vec![MenuCommand::Resume]);
    }

    /// T08-177: the guest of a server finds the players and the chapter's restart, and no saves, which are not theirs to make.
    #[test]
    fn a_server_s_guest_has_the_votes_in_the_pause_menu() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        m.set_coop_role(CoopRole::Client);
        m.set_votes(true);
        m.open_pause();
        assert_eq!(m.screen(), ScreenId::PauseServer);
        nav(&mut m, NavInput::Down);
        let chosen = nav(&mut m, NavInput::Activate);
        assert_eq!(chosen, vec![MenuCommand::OpenPlayers]);
        nav(&mut m, NavInput::Down);
        let chosen = nav(&mut m, NavInput::Activate);
        assert_eq!(chosen, vec![MenuCommand::RestartChapter]);
        let saves = |i: &Item| matches!(i, Item::Button { action, .. } if matches!(action, Action::SaveGame | Action::LoadGame));
        assert!(!items(ScreenId::PauseServer).iter().any(saves));
        // T10-151: and the levels where they may choose one.
        m.set_level_votes(true);
        m.open_pause();
        assert_eq!(m.screen(), ScreenId::PauseServerLevels);
        nav_n(&mut m, NavInput::Down, 3);
        let chosen = nav(&mut m, NavInput::Activate);
        assert_eq!(chosen, vec![MenuCommand::OpenLevelVote]);
        m.set_votes(false);
        m.open_pause();
        assert_eq!(m.screen(), ScreenId::PauseOriginal);
    }

    #[test]
    fn pause_quit_in_co_op_asks_the_co_op_question_and_yes_leaves() {
        let mut m = Menu::new(Settings::default());
        m.open_pause();
        m.set_coop_role(CoopRole::Host);
        let quit = m.perform(Action::Ask(Question::LeaveGame));
        assert!(quit.is_empty());
        assert!(m.question_focus().is_some());
        assert_eq!(
            m.question.as_ref().map(|a| a.question),
            Some(Question::LeaveCoopHost)
        );
    }

    /// The plain pause menu with the cursor on "Restart Chapter".
    fn restart_chapter_focused(role: CoopRole) -> Menu {
        let mut m = Menu::new(Settings::default());
        m.open_pause();
        m.set_coop_role(role);
        nav_n(&mut m, NavInput::Down, 4);
        assert_eq!(
            items(m.screen())[m.focused().unwrap()],
            Item::Button {
                label: "Restart Chapter",
                action: Action::AskRestartChapter
            }
        );
        m
    }

    #[test]
    fn the_cheat_panel_opens_over_the_pause_menu_and_closes_on_a_button() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        assert!(!m.open_cheats(), "not on the main menu");
        m.open_pause();
        assert!(m.open_cheats());
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::Cheat(CheatButton::GiveAll)]
        );
        assert_eq!(m.screen(), ScreenId::PauseOriginal);
    }

    #[test]
    fn the_pause_menu_has_the_players_settings_between_load_and_options() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        m.open_pause();
        nav_n(&mut m, NavInput::Down, 3);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::OpenProfileSettings]
        );
        assert_eq!(m.screen(), ScreenId::PauseOriginal);
        nav(&mut m, NavInput::Down);
        nav(&mut m, NavInput::Activate);
        assert_eq!(m.screen(), ScreenId::Options);
    }

    #[test]
    fn a_release_counts_as_a_click_only_over_the_button_pressed() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        let rects = m.item_rects();
        let centre = |i: usize| crate::Vec2 {
            x: rects[i].x + rects[i].w / 2.0,
            y: rects[i].y + rects[i].h / 2.0,
        };
        let quit = items(ScreenId::Title).len() - 1;
        let at = centre(quit);
        assert!(!m.release_activates(at), "nothing was pressed");
        m.handle(UiInput::PointerPressed(at));
        assert!(m.release_activates(at));
        assert!(!m.release_activates(centre(0)));
        m.handle(UiInput::PointerReleased(at));
        // The question "Quit?" keeps the screen: its buttons count too.
        let yes = m.question().expect("the question").yes;
        let yes = crate::Vec2 {
            x: yes.x + yes.w / 2.0,
            y: yes.y + yes.h / 2.0,
        };
        m.handle(UiInput::PointerPressed(yes));
        assert!(m.release_activates(yes));
    }

    #[test]
    fn restart_chapter_asks_first_and_only_yes_restarts() {
        let mut m = restart_chapter_focused(CoopRole::None);
        assert!(nav(&mut m, NavInput::Activate).is_empty());
        assert_eq!(
            m.question().map(|q| q.lines),
            Some(Question::RestartChapter.lines())
        );
        assert!(
            Question::RestartChapter.lines()[0]
                .starts_with("Are you sure you want to restart this chapter")
        );
        // The question opens on "No": Back is swallowed and Enter cancels.
        assert!(nav(&mut m, NavInput::Back).is_empty());
        assert!(nav(&mut m, NavInput::Activate).is_empty());
        assert!(m.question().is_none(), "cancelled");

        nav(&mut m, NavInput::Activate);
        nav(&mut m, NavInput::Left);
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            vec![MenuCommand::RestartChapter]
        );
    }

    #[test]
    fn a_co_op_host_may_restart_the_chapter_but_a_client_may_not() {
        let mut host = restart_chapter_focused(CoopRole::Host);
        nav(&mut host, NavInput::Activate);
        assert!(host.question().is_some());

        let mut client = restart_chapter_focused(CoopRole::Client);
        // T09-913: nothing is asked, and the app is told so that it can say why nothing is restarted.
        assert_eq!(
            nav(&mut client, NavInput::Activate),
            vec![MenuCommand::RestartChapter]
        );
        assert!(client.question().is_none(), "nothing is asked");
    }

    /// T03-143: the system's Back on a phone at the main menu used to do nothing; now it walks to Quit, and from there asks
    /// the question the Quit row asks, so that Back twice and a "yes" leave the game, never without a visible step.
    #[test]
    fn with_a_finger_back_at_the_main_menu_leads_to_quit_and_asks() {
        crate::finger::with_press(Some(116.6), || {
            let mut m = Menu::new(Settings::default());
            m.set_original(true);
            assert_eq!(m.screen(), ScreenId::Title);
            assert_eq!(m.focused(), Some(0));
            assert!(nav(&mut m, NavInput::Back).is_empty());
            assert_eq!(m.focused(), Some(11), "QUIT is focused");
            assert!(m.item_rects()[11].h > 1.0, "and in view");
            assert!(m.question().is_none(), "nothing is asked yet");
            assert!(nav(&mut m, NavInput::Back).is_empty());
            assert_eq!(
                m.question().map(|q| q.lines),
                Some(Question::QuitProgram.lines())
            );
            // The question swallows Back; only its "yes" quits.
            assert!(nav(&mut m, NavInput::Back).is_empty());
            nav(&mut m, NavInput::Left);
            assert_eq!(nav(&mut m, NavInput::Activate), vec![MenuCommand::Quit]);
        });
    }

    #[test]
    fn with_a_finger_back_at_the_placeholder_main_menu_also_asks_before_it_quits() {
        crate::finger::with_press(Some(116.6), || {
            let mut m = Menu::new(Settings::default());
            assert_eq!(m.screen(), ScreenId::Main);
            assert!(nav(&mut m, NavInput::Back).is_empty());
            assert_eq!(m.focused(), Some(4), "Quit");
            assert!(nav(&mut m, NavInput::Back).is_empty());
            assert!(m.question().is_some());
        });
    }

    /// The PC's Escape at the main menu stays what it was: nothing.
    #[test]
    fn without_a_finger_back_at_the_main_menu_still_does_nothing() {
        let mut m = Menu::new(Settings::default());
        m.set_original(true);
        assert!(nav(&mut m, NavInput::Back).is_empty());
        assert_eq!(m.focused(), Some(0));
        assert!(nav(&mut m, NavInput::Back).is_empty());
        assert_eq!(m.focused(), Some(0));
        assert!(m.question().is_none());
    }
}
