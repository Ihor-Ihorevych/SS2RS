//! Our own messages in the player's language (T10-053, T10-151): the sentences the game says that the original's text tables have no key for.
//!
//! The menus and the HUD build many of these from parts: "Cannot load: {why}", "Friends on your network join with {list}". The code that builds them writes
//! English, so a sentence is put into the language in force **where it is shown**: it is matched against the templates of [`MESSAGES`] (English text with
//! `{name}` holes, each with a key of its own, `SS2RSMsg.*`), the translation of the template is taken from the string tables
//! ([`crate::l10n::own_table`] has the German and the Russian one), and the holes are filled with what the English sentence had in them. What a hole holds is put into
//! the language too when it is a sentence of ours (the "why" of "Cannot load: {why}"). A sentence no template fits is shown as it was written, so a
//! text that has no entry reads English, never wrong.
//!
//! A hole named `list` holds addresses joined by " or "; the joining word is translated too.
//!
//! **Stand-in:** German (`own_deu.txt`) and Russian (`own_rus.txt`, T10-194) are the only languages that have lines; every other one reads English.
//! A Russian sentence whose holes need another case or number than the English one (a name, a count) is worded so that it does not: "files: {n}", "{n} min. ago".

use std::borrow::Cow;

use crate::l10n::StringTable;

/// The joining word of two addresses: the one template a list is said by (not in [`MESSAGES`]: it would fit any text with an " or " in it).
const OR: (&str, &str) = ("SS2RSMsg.Or", "{a} or {b}");

/// The deepest a hole is translated in turn ("Cannot load: {why}" where the why has a hole of its own).
const DEPTH: usize = 3;

/// The key and the English text of every message of ours that is built in parts or shown by a screen that has no key for it.
///
/// A text without a hole must be said as it is; a hole must have a word of text before it (two holes side by side, or a hole that is the whole text, would
/// fit anything).
pub const MESSAGES: &[(&str, &str)] = &[
    // The co-op addresses (`coop_addr`).
    (
        "SS2RSMsg.JoinNone",
        "No network address found: join with this PC's IP address and port {port}",
    ),
    (
        "SS2RSMsg.JoinList",
        "Friends on your network join with {list}",
    ),
    ("SS2RSMsg.HostingPort", "Hosting on UDP port {port}"),
    ("SS2RSMsg.HostingList", "Hosting. Others join at {list}"),
    (
        "SS2RSMsg.InviteOver",
        "{near}, over the internet at {address}",
    ),
    (
        "SS2RSMsg.InternetNote",
        "Over the internet: forward UDP port {port} on your router, or run: ngrok tcp {port}",
    ),
    (
        "SS2RSMsg.RouterAsking",
        "Asking the router to open UDP port {port}...",
    ),
    ("SS2RSMsg.RouterPublic", "Over the internet: {address}"),
    (
        "SS2RSMsg.RouterFailed",
        "The router did not open the port. {reason}. Or run: ngrok tcp {port}",
    ),
    (
        "SS2RSMsg.RouterShared",
        "The router's outside address {address} is not a public one (your provider shares it), so a port cannot be forwarded.\nRun: ngrok tcp {port}  (docs/COOP.md)",
    ),
    // What is wrong with a typed address.
    (
        "SS2RSMsg.AddressEmpty",
        "Type the host's address, like 192.168.1.20:25600",
    ),
    (
        "SS2RSMsg.AddressBadPort",
        "The port after the colon is a number from 1 to 65535",
    ),
    (
        "SS2RSMsg.AddressBadCharacter",
        "The address has a character it cannot have (a space?)",
    ),
    (
        "SS2RSMsg.AddressMalformed",
        "That is not an address. Use HOST or HOST:PORT, like 192.168.1.20:25600",
    ),
    // How a join ended.
    (
        "SS2RSMsg.CannotResolve",
        "Could not resolve that address. Check how it is spelled and try again",
    ),
    (
        "SS2RSMsg.NoConnection",
        "Could not open a network connection on this PC",
    ),
    ("SS2RSMsg.DifferentVersion", "Different version: {reason}"),
    ("SS2RSMsg.Refused", "Refused: {reason}"),
    (
        "SS2RSMsg.NoAnswer",
        "No answer from {address}. Is the host running and the port open?",
    ),
    (
        "SS2RSMsg.NameTaken",
        "That name is taken on this host. Pick another name and join again",
    ),
    (
        "SS2RSMsg.NameRefused",
        "That name cannot be used. Pick another name",
    ),
    (
        "SS2RSMsg.HostFull",
        "The host is full. Try again when someone leaves",
    ),
    (
        "SS2RSMsg.HostNewer",
        "Different version: the host is newer ({numbers}). Update this game",
    ),
    (
        "SS2RSMsg.HostNewerPlain",
        "Different version: the host is newer. Update this game",
    ),
    (
        "SS2RSMsg.HostOlder",
        "Different version: the host is older ({numbers}). The host needs to update",
    ),
    (
        "SS2RSMsg.HostOlderPlain",
        "Different version: the host is older. The host needs to update",
    ),
    (
        "SS2RSMsg.OtherSource",
        "Different version: the builds are not from the same source",
    ),
    ("SS2RSMsg.Banned", "You are banned from this host"),
    ("SS2RSMsg.HostStopped", "The host stopped the game"),
    (
        "SS2RSMsg.OtherLevelVersion",
        "This level is not the same in your copy of Serious Sam 2 and in the host's. You need the same patches of the game",
    ),
    ("SS2RSMsg.RecordingOver", "The recording is over"),
    (
        "SS2RSMsg.HostSilent",
        "Lost the host: no answer for a minute. Check your network, then join again",
    ),
    ("SS2RSMsg.YouLeft", "You left the game"),
    ("SS2RSMsg.Removed", "The host removed you: {why}"),
    ("SS2RSMsg.Idle", "you did nothing for {n} minutes"),
    ("SS2RSMsg.VotedOut", "the other players voted you out"),
    (
        "SS2RSMsg.VotedOutWait",
        "the other players voted you out. Try again in {n} min",
    ),
    (
        "SS2RSMsg.ThrownOutWait",
        "the host threw you out. Try again in {n} min",
    ),
    ("SS2RSMsg.Lost", "Connection lost: {reason}"),
    ("SS2RSMsg.LeftCoop", "Left the co-op game"),
    // The banner of a joined or hosted game.
    (
        "SS2RSMsg.WaitLevel",
        "Waiting for the host to choose the level...",
    ),
    ("SS2RSMsg.Connecting", "Connecting to {address}..."),
    (
        "SS2RSMsg.Reconnecting",
        "Reconnecting to the host... {seconds}",
    ),
    ("SS2RSMsg.ReconnectingPlain", "Reconnecting to the host..."),
    (
        "SS2RSMsg.WaitSnapshot",
        "Waiting for the host's first snapshot...",
    ),
    ("SS2RSMsg.WaitHost", "Waiting for the host..."),
    // T08-145: hosting or joining that cannot go on, and the way out of the wait.
    (
        "SS2RSMsg.CannotHost",
        "Cannot host on port {port}: it is in use or not allowed. Choose another port.",
    ),
    (
        "SS2RSMsg.CannotFind",
        "Cannot find {name}. Check the address.",
    ),
    (
        "SS2RSMsg.Locked",
        "Too many wrong passwords. Try again in {seconds} seconds.",
    ),
    (
        "SS2RSMsg.LockedOne",
        "Too many wrong passwords. Try again in 1 second.",
    ),
    ("SS2RSMsg.CancelJoin", "Cancel"),
    ("SS2RSMsg.CancelHint", "Esc or Back also cancels"),
    // The screen on which the touch controls are arranged (`ss2-app`'s `touch_overlay`).
    (
        "SS2RSMsg.TouchEditHint",
        "Drag to move. Tap one, then - or + to resize.",
    ),
    // T03-073: the words on the buttons of the screen on which the touch controls are arranged.
    ("SS2RSMsg.TouchEditDone", "DONE"),
    ("SS2RSMsg.TouchEditReset", "RESET"),
    ("SS2RSMsg.TouchEditCancel", "CANCEL"),
    ("SS2RSMsg.TouchEditCompact", "COMPACT"),
    ("SS2RSMsg.TouchEditLarge", "LARGE"),
    ("SS2RSMsg.TouchEditUndo", "UNDO"),
    ("SS2RSMsg.CannotLoadLevel", "Cannot load {name}: {why}"),
    // The list of found games: what is wrong with a game's build.
    (
        "SS2RSMsg.GamePassword",
        "{level}   {players}/{max}   PASSWORD",
    ),
    (
        "SS2RSMsg.GameOlder",
        "{level}   {players}/{max}   OLDER VERSION",
    ),
    (
        "SS2RSMsg.GameNewer",
        "{level}   {players}/{max}   NEWER VERSION",
    ),
    (
        "SS2RSMsg.GameOther",
        "{level}   {players}/{max}   DIFFERENT VERSION",
    ),
    (
        "SS2RSMsg.JoinOlder",
        "Different version: {name} runs an older build. The host needs to update.",
    ),
    (
        "SS2RSMsg.JoinNewer",
        "Different version: {name} runs a newer build. Update this game.",
    ),
    (
        "SS2RSMsg.JoinOther",
        "Different version: {name} runs another build. Use the same one.",
    ),
    // The same for a game with other mods (T13-006).
    (
        "SS2RSMsg.GameOtherMods",
        "{level}   {players}/{max}   OTHER MODS",
    ),
    (
        "SS2RSMsg.ModsTheirs",
        "Different mods: the host plays with {theirs}, and you with {own}. Pick the same ones in the same order on the SELECT MOD page of the main menu",
    ),
    (
        "SS2RSMsg.ModsFiles",
        "Different mods: the host has other files than you of {mods}. Install the same version as the host",
    ),
    (
        "SS2RSMsg.ModsDifferNone",
        "Different mods: You have no mod on, and the host plays with other ones (another mod, another version of one, or another order). Ask the host which mods are on, then pick the same ones, with the same files, on the SELECT MOD page of the main menu. If the host plays without mods, switch yours off",
    ),
    (
        "SS2RSMsg.ModsDiffer",
        "Different mods: You have these mods on: {mods}, and the host plays with other ones (another mod, another version of one, or another order). Ask the host which mods are on, then pick the same ones, with the same files, on the SELECT MOD page of the main menu. If the host plays without mods, switch yours off",
    ),
    // The lists of saves, demos, movies, mods, players.
    ("SS2RSMsg.NewSave", "NEW SAVE"),
    ("SS2RSMsg.QuickSave", "QUICK SAVE"),
    ("SS2RSMsg.CoopQuickSave", "CO-OP QUICK SAVE"),
    ("SS2RSMsg.AutoSave", "AUTOSAVE"),
    ("SS2RSMsg.LeftOff", "WHERE YOU LEFT OFF"),
    ("SS2RSMsg.CoopAutoSave", "CO-OP AUTOSAVE"),
    ("SS2RSMsg.CoopGame", "CO-OP GAME"),
    ("SS2RSMsg.CoopLeftOff", "CO-OP: WHERE YOU LEFT OFF"),
    ("SS2RSMsg.CustomLeftOff", "CUSTOM LEVEL: WHERE YOU LEFT OFF"),
    ("SS2RSMsg.NoMovies", "No movies."),
    ("SS2RSMsg.NoDemos", "No demos."),
    ("SS2RSMsg.NoMods", "No mods are installed."),
    ("SS2RSMsg.NoModsPhone", crate::slot_screen::NO_MODS_PHONE),
    ("SS2RSMsg.NoModsPc", crate::slot_screen::NO_MODS_PC),
    ("SS2RSMsg.NoSaves", "No saved games."),
    ("SS2RSMsg.Damaged", "Damaged save"),
    ("SS2RSMsg.OtherVersionSave", "Save of another version"),
    // The lines under the picture of a save (`menu_strings::detail_text`).
    ("SS2RSMsg.SavePlayed", "played {time}"),
    ("SS2RSMsg.SaveScore", "score {score}"),
    ("SS2RSMsg.SaveKills", "kills {kills}"),
    ("SS2RSMsg.SaveDeaths", "deaths {deaths}"),
    ("SS2RSMsg.SaveSecrets", "secrets {secrets}"),
    ("SS2RSMsg.SaveMods", "mods: {mods}"),
    ("SS2RSMsg.JustNow", "just now"),
    ("SS2RSMsg.MinAgo", "{n} min ago"),
    ("SS2RSMsg.HoursAgo", "{n} h ago"),
    ("SS2RSMsg.DaysAgo", "{n} days ago"),
    ("SS2RSMsg.DayAgo", "1 day ago"),
    ("SS2RSMsg.InUse", "IN USE"),
    ("SS2RSMsg.ModOn", "ON"),
    ("SS2RSMsg.ModOff", "OFF"),
    ("SS2RSMsg.ModNotRun", "NOT RUN"),
    ("SS2RSMsg.OnOffOrder", "on / off, left / right: order"),
    // The short line over a list.
    ("SS2RSMsg.CannotSaveNow", "The game cannot be saved now."),
    ("SS2RSMsg.CannotLoad", "Cannot load: {why}"),
    ("SS2RSMsg.CannotSave", "Cannot save: {why}"),
    ("SS2RSMsg.CannotContinue", "Cannot continue: {why}"),
    ("SS2RSMsg.CannotPlay", "Cannot play: {why}"),
    (
        "SS2RSMsg.RecordingVersion",
        "this recording was made by {build}, which this version cannot play",
    ),
    ("SS2RSMsg.RecordingAt", "Recording: {at} of {length}"),
    (
        "SS2RSMsg.RecordingFast",
        "Recording, {n} times as fast: {at} of {length}",
    ),
    ("SS2RSMsg.RecordingKeys", "Jump: play faster. Menu: pause"),
    (
        "SS2RSMsg.RecordingMods",
        "this recording was made with other mods than are on now",
    ),
    ("SS2RSMsg.ThrownOut", "{name} was thrown out."),
    ("SS2RSMsg.PlayerLeft", "That player has left."),
    ("SS2RSMsg.VotedToThrow", "You voted to throw {name} out."),
    ("SS2RSMsg.VotedForLevel", "You voted for {name}."),
    (
        "SS2RSMsg.LevelVoteNote",
        "On this server the players choose the level: more than half of them have to agree.",
    ),
    (
        "SS2RSMsg.VoteNote",
        "On this server the players decide together: more than half of the others have to agree.",
    ),
    // T10-209: what a server says in the chat about votes ([`say_of_a_server`]); it writes English to everybody.
    (
        "SS2RSMsg.VoteOut",
        "Throw {name} out? {have} of {need} votes. To agree, write !kick {name}",
    ),
    (
        "SS2RSMsg.VoteLevel",
        "Go to {level}? {have} of {need} votes. To agree, write !map {level}",
    ),
    (
        "SS2RSMsg.VoteRestart",
        "Start the chapter again? {have} of {need} votes. To agree, write !restart",
    ),
    ("SS2RSMsg.VoteIsOut", "{name} was voted out"),
    ("SS2RSMsg.VoteIsLevel", "The game goes to {level}"),
    ("SS2RSMsg.VoteIsRestart", "The chapter starts again"),
    ("SS2RSMsg.VoteNotLoaded", "{level} could not be loaded"),
    (
        "SS2RSMsg.VoteNoLevels",
        "This server does not let its players choose the level",
    ),
    (
        "SS2RSMsg.VoteWhichLevel",
        "Which level? Write !map and the beginning of its name, like !map 1_2",
    ),
    (
        "SS2RSMsg.VoteWho",
        "Who? Write !kick and the name of another player",
    ),
    (
        "SS2RSMsg.VoteTooFew",
        "It takes two players to vote a third one out",
    ),
    // T10-209: the keys of the keyboard on the screen.
    ("SS2RSMsg.KeySpace", "space"),
    ("SS2RSMsg.KeyDelete", "delete"),
    ("SS2RSMsg.KeyEnter", "ENTER"),
    ("SS2RSMsg.KeyCancel", "cancel"),
    ("SS2RSMsg.KeyPaste", "paste"),
    ("SS2RSMsg.NotSaved", "The game was not saved: {why}"),
    ("SS2RSMsg.PassedOver", "A newer save was not loaded: {why}"),
    (
        "SS2RSMsg.NextNotSaved",
        "The next level was not saved: {why}",
    ),
    ("SS2RSMsg.GameLoaded", "Game loaded"),
    (
        "SS2RSMsg.BackupLoaded",
        "The saved game is damaged. The one before it was loaded.",
    ),
    (
        "SS2RSMsg.OtherMods",
        "This game was saved with {saved} and is loaded with {now}. It may not play as it did.",
    ),
    ("SS2RSMsg.NoMod", "no mods"),
    ("SS2RSMsg.NotNow", "not now"),
    (
        "SS2RSMsg.OnlyHost",
        "only the host can do that in a co-op game",
    ),
    ("SS2RSMsg.NoSaveFolder", "there is no save folder"),
    ("SS2RSMsg.NoLevelPlayed", "no level is being played"),
    ("SS2RSMsg.NoSavedGame", "there is no saved game"),
    (
        "SS2RSMsg.SaveLevelMissing",
        "this save is of the level \"{id}\", which this game does not have",
    ),
    (
        "SS2RSMsg.OnlyHostRestart",
        "Only the host can restart the level",
    ),
    (
        "SS2RSMsg.OnlyHostChapter",
        "Only the host can restart the chapter",
    ),
    ("SS2RSMsg.NoChapter", "This level has no chapter to restart"),
    (
        "SS2RSMsg.NextMissing",
        "The next level ({name}) is not installed.",
    ),
    (
        "SS2RSMsg.ChatNotSent",
        "Not sent: the host does not answer.",
    ),
    // The mod page.
    ("SS2RSMsg.ModStatusBlocked", "Cannot be turned on"),
    ("SS2RSMsg.ModStatusRunning", "On: running now"),
    ("SS2RSMsg.ModStatusStarts", "On: starts when you leave"),
    ("SS2RSMsg.ModStatusStops", "Off: stops when you leave"),
    ("SS2RSMsg.ModStatusOff", "Off"),
    ("SS2RSMsg.ModBy", "By {author}"),
    ("SS2RSMsg.ModCannotRun", "Cannot run: {why}."),
    (
        "SS2RSMsg.ModDataOnly",
        "Data only: it changes the game's files, not its program.",
    ),
    ("SS2RSMsg.ModNeeds", "Needs {mods} (turned on with it)."),
    (
        "SS2RSMsg.ModLoaded",
        "Loaded {n} of {total}; a later mod wins.",
    ),
    ("SS2RSMsg.ModFileOne", "Mod file {id}.mod; 1 archive."),
    ("SS2RSMsg.ModFileMany", "Mod file {id}.mod; {n} archives."),
    (
        "SS2RSMsg.ModSharesNone",
        "It shares no file with another mod.",
    ),
    (
        "SS2RSMsg.ModShares",
        "Files other mods have too: {won} won, {lost} lost.",
    ),
    (
        "SS2RSMsg.ModNativeSelf",
        "it needs program code of its own ({modules}), which this game cannot run",
    ),
    (
        "SS2RSMsg.ModNativeOther",
        "that one has program code of its own ({modules}), which this game cannot run",
    ),
    (
        "SS2RSMsg.ModArchive",
        "its archive {archive} cannot be opened",
    ),
    (
        "SS2RSMsg.ModMissing",
        "it needs the mod {id}, which is not installed",
    ),
    ("SS2RSMsg.ModNeedsBad", "it needs the mod {id}, and {why}"),
    (
        "SS2RSMsg.ModCircle",
        "it and the mods it needs need each other in a circle",
    ),
    (
        "SS2RSMsg.ModNoFile",
        "the folder Content has no file {id}.mod",
    ),
    (
        "SS2RSMsg.ModBadFile",
        "its .mod file cannot be read ({reason})",
    ),
    (
        "SS2RSMsg.ModNoArchive",
        "there is no .gro archive with files directly in its folder Content/{id}",
    ),
    ("SS2RSMsg.ModCannotOn", "{name} cannot be turned on: {why}."),
    ("SS2RSMsg.ModStays", "{name} stays: another mod needs it."),
    (
        "SS2RSMsg.ModOrder",
        "A mod is loaded after the mods it needs.",
    ),
    (
        "SS2RSMsg.ModNotSaved",
        "The choice could not be saved: {why}",
    ),
    (
        "SS2RSMsg.ModNoFolder",
        "There is no folder to keep the choice in.",
    ),
    ("SS2RSMsg.ModCannotList", "Cannot list the mods: {why}"),
    (
        "SS2RSMsg.ModCannotChange",
        "The mods could not be changed: {why}",
    ),
    (
        "SS2RSMsg.ModCommandLine",
        "--mod chose the mods of this run; this choice counts from the next start without it.",
    ),
    (
        "SS2RSMsg.ModLeave",
        "The mods change when you leave this page.",
    ),
    // Files that could not be written, the updater, the links.
    (
        "SS2RSMsg.WriteSettings",
        "Your settings could not be saved.\nThe disk may be full or the folder may be read-only. They hold until the game is closed.",
    ),
    (
        "SS2RSMsg.WriteRecords",
        "Your best times could not be saved.\nThe disk may be full or the folder may be read-only.",
    ),
    (
        "SS2RSMsg.WriteProfiles",
        "Your choice of character could not be saved.\nThe disk may be full or the folder may be read-only.",
    ),
    (
        "SS2RSMsg.WriteRecording",
        "This game is not recorded any more.\nThe disk may be full or the folder may be read-only.",
    ),
    (
        "SS2RSMsg.FileSetAside",
        "One of your files could not be read, and the game goes on without it.\nIt is kept in its folder, with \".damaged\" after its name.",
    ),
    (
        "SS2RSMsg.SlowPicture",
        "The picture is drawn by the processor, so the game is very slow.\nInstall the newest driver of your graphics card (NVIDIA, AMD or Intel).",
    ),
    (
        "SS2RSMsg.UpdateFailed",
        "The update did not work; the game is as it was.\nThe new version is at github.com/Ihor-Ihorevych/SS2RS/releases",
    ),
    (
        "SS2RSMsg.UpdateWhere",
        "The new version is at\ngithub.com/Ihor-Ihorevych/SS2RS/releases",
    ),
    ("SS2RSMsg.UpdateGetting", "Getting SS2RS {version}: {mb} MB"),
    (
        "SS2RSMsg.WebsiteLink",
        "The website: {link}\nThe link could not be opened from here.",
    ),
    (
        "SS2RSMsg.TelegramLink",
        "The Telegram group: {link}\nThe link could not be opened from here.",
    ),
    (
        "SS2RSMsg.NoRoom",
        "{name} does not fit in the graphics memory: lower the Texture detail in the video options.",
    ),
    // What the renderer made cheaper in play (`ss2_render::memory_notes`).
    (
        "SS2RSMsg.LessSmoothing",
        "The graphics card is short of memory: anti-aliasing went from {was}x to {now}x. Lower the Texture detail or the Resolution in the video options to get it back.",
    ),
    (
        "SS2RSMsg.SmallerPicture",
        "The graphics card is short of memory: the 3D picture is drawn at {percent} % of the window. Lower the Resolution in the video options to get it back.",
    ),
    (
        "SS2RSMsg.NoRoomForPicture",
        "The graphics card has no memory left for the 3D picture. Lower the Resolution and the Texture detail in the video options.",
    ),
    // Why a game was not saved or loaded (`ss2_game::save_game`).
    ("SS2RSMsg.SaveDiskFull", "the disk is full"),
    (
        "SS2RSMsg.SaveDenied",
        "the system denied access to the save file",
    ),
    ("SS2RSMsg.SaveReadOnly", "the save folder is read-only"),
    ("SS2RSMsg.SaveNotOne", "not a saved game"),
    ("SS2RSMsg.SaveDamaged", "the saved game is damaged"),
    (
        "SS2RSMsg.SaveNewer",
        "this save was made by a newer version of the game",
    ),
    (
        "SS2RSMsg.SaveOlder",
        "this save was made by an older version of the game that can no longer be read",
    ),
    (
        "SS2RSMsg.SaveUnreadable",
        "this save cannot be read by this version of the game",
    ),
    (
        "SS2RSMsg.SaveOtherClasses",
        "the saved game was made by another build of the game (the entity classes differ)",
    ),
    (
        "SS2RSMsg.SaveOtherBuild",
        "the saved game was made by another build of the game ({error})",
    ),
    (
        "SS2RSMsg.LevelNotLoaded",
        "{name} could not be loaded: {why}",
    ),
    (
        "SS2RSMsg.OneCharacter",
        "There is only one character to choose.",
    ),
    ("SS2RSMsg.DemoLoadingPad", "Loading the demo...  (B: back)"),
    (
        "SS2RSMsg.DemoLoadingKeys",
        "Loading the demo...  (Esc: back)",
    ),
    ("SS2RSMsg.OutOfLives", "Out of lives - watching {name}"),
    ("SS2RSMsg.Watching", "Watching {name}"),
    (
        "SS2RSMsg.WatchKeys",
        "{next}: next player   {previous}: previous player",
    ),
    // The lists of the single player setup and of the level picker.
    ("SS2RSMsg.SetupTitle", "SINGLE PLAYER SETTINGS"),
    ("SS2RSMsg.SetupDifficulty", "DIFFICULTY"),
    ("SS2RSMsg.SetupMultiplier", "ENEMY MULTIPLIER"),
    ("SS2RSMsg.SetupMaxMultiplier", "ENEMY MAX MULTIPLIER"),
    ("SS2RSMsg.SetupRocketJumping", "ENABLE ROCKET JUMPING"),
    ("SS2RSMsg.SetupCombo", "USE COMBO WEAPONS"),
    ("SS2RSMsg.SetupSprinting", "ENABLE SPRINTING"),
    ("SS2RSMsg.SetupLives", "USE LIVES"),
    ("SS2RSMsg.SetupStart", "START GAME"),
    ("SS2RSMsg.SetupSelect", "SELECT LEVEL"),
    ("SS2RSMsg.SetupYes", "YES"),
    ("SS2RSMsg.SetupNo", "NO"),
    ("SS2RSMsg.SetupNone", "NONE"),
    ("SS2RSMsg.SetupEasy", "EASY"),
    ("SS2RSMsg.SetupHard", "HARD"),
    (
        "SS2RSMsg.SetupWarning",
        "Warning: These options may have detrimental effects on performance and gameplay. Use at your own risk.",
    ),
    (
        "SS2RSMsg.SetupHintPad",
        "A: choose    Left/Right: change    B: back",
    ),
    (
        "SS2RSMsg.SetupHintTouch",
        "Tap a box to change it, drag them to see the others.",
    ),
    (
        "SS2RSMsg.SetupHintKeys",
        "Enter: choose    Left/Right: change    Esc or right button: back",
    ),
    ("SS2RSMsg.PickerTitle", "Choose a level"),
    ("SS2RSMsg.PickerEmpty", "No levels found in the game data"),
    (
        "SS2RSMsg.PickerHintPad",
        "A: play    Left/Right: a page    B: back",
    ),
    (
        "SS2RSMsg.PickerHintTouch",
        "Tap a level to play it, drag the list to see the others.",
    ),
    (
        "SS2RSMsg.PickerHintKeys",
        "Enter: play    Left/Right or wheel: scroll    Esc or right button: back",
    ),
];

/// [`say`] for a line of a check: a problem has a label before its sentence, advice an arrow. They come off first: with the label on,
/// the sentence "{name} is missing" would take it for a part of the name.
pub fn say_finding(strings: &StringTable, line: &str) -> String {
    for (key, label) in [
        ("SS2RSImport.Error", "ERROR: "),
        ("SS2RSImport.Warning", "WARNING: "),
        ("SS2RSImport.Note", "NOTE: "),
    ] {
        if let Some(why) = line.strip_prefix(label) {
            let template = format!("{key}={label}{{why}}");
            return strings
                .translate(&template)
                .replace("{why}", &say(strings, why));
        }
    }
    let at = line.find("-> ").filter(|at| line[..*at].trim().is_empty());
    let (arrow, text) = line.split_at(at.map_or(0, |at| at + 3));
    format!("{arrow}{}", say(strings, text))
}

/// Every template there is: the messages above, those of the game-data import (`crate::import_texts`, T10-195) and those of a game that
/// stops (`crate::trouble_texts`, T10-214).
fn catalog() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    MESSAGES
        .iter()
        .chain(crate::import_texts::MESSAGES)
        .chain(crate::trouble_texts::MESSAGES)
}

/// The parts of `template`: the text before the first hole, then the name of each hole with the text after it.
fn parts(template: &str) -> (&str, Vec<(&str, &str)>) {
    let Some(first) = template.find('{') else {
        return (template, Vec::new());
    };
    let head = &template[..first];
    let mut holes = Vec::new();
    let mut rest = &template[first..];
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let name = &after[..close];
        let tail = &after[close + 1..];
        let end = tail.find('{').unwrap_or(tail.len());
        holes.push((name, &tail[..end]));
        rest = &tail[end..];
    }
    (head, holes)
}

/// What `text` has in the holes of `template`, by name in the order they stand; `None` when it is not the template's sentence.
fn fit<'a>(template: &str, text: &'a str) -> Option<Vec<(String, &'a str)>> {
    let (head, holes) = parts(template);
    let mut rest = text.strip_prefix(head)?;
    if holes.is_empty() {
        return rest.is_empty().then(Vec::new);
    }
    let mut found = Vec::with_capacity(holes.len());
    for (i, (name, tail)) in holes.iter().enumerate() {
        let last = i + 1 == holes.len();
        let value = if last {
            let body = rest.strip_suffix(tail)?;
            rest = "";
            body
        } else {
            let at = rest.find(tail)?;
            let value = &rest[..at];
            rest = &rest[at + tail.len()..];
            value
        };
        // A count or a size starts with a digit: "{done} of {total}" is no sentence of any other text with an "of" in it (T10-195).
        let a_number = ["done", "total", "shown", "got", "expected"].contains(name);
        if value.is_empty() || (a_number && !value.starts_with(|c: char| c.is_ascii_digit())) {
            return None;
        }
        found.push(((*name).to_owned(), value));
    }
    Some(found)
}

/// How much of `template` is fixed text: of two that fit, the one with more of it is the sentence meant.
fn fixed_len(template: &str) -> usize {
    let (head, holes) = parts(template);
    head.len() + holes.iter().map(|(_, tail)| tail.len()).sum::<usize>()
}

/// The sentence for one line (or one run of lines) of `text`, if a template fits it.
fn one(strings: &StringTable, text: &str, depth: usize) -> Option<String> {
    one_of(catalog(), strings, text, depth)
}

/// [`one`] among `templates`.
fn one_of(
    templates: impl Iterator<Item = &'static (&'static str, &'static str)>,
    strings: &StringTable,
    text: &str,
    depth: usize,
) -> Option<String> {
    let (key, english, found) = templates
        .filter_map(|(key, english)| fit(english, text).map(|found| (*key, *english, found)))
        .max_by_key(|(_, english, _)| fixed_len(english))?;
    let mut said = strings.translate(&format!("{key}={english}")).into_owned();
    for (name, value) in found {
        let value = if depth == 0 {
            Cow::Borrowed(value)
        } else if name == "list" || name == "near" {
            Cow::Owned(list(strings, value))
        } else if name == "skipped" || name == "mods" {
            Cow::Owned(skipped_list(strings, value))
        } else {
            say_at(strings, value, depth - 1)
        };
        said = said.replace(&format!("{{{name}}}"), &value);
    }
    Some(said)
}

/// Addresses joined by " or ", the joining word in the language in force, and after them the one for the internet.
fn list(strings: &StringTable, text: &str) -> String {
    if text.contains(", over the internet at ")
        && let Some(said) = one(strings, text, 1)
    {
        return said;
    }
    let mut parts = text.split(" or ");
    let mut said = parts.next().unwrap_or_default().to_owned();
    for next in parts {
        let joined = strings
            .translate(&format!("{}={}", OR.0, OR.1))
            .into_owned();
        said = joined.replace("{a}", &said).replace("{b}", next);
    }
    said
}

/// What the import leaves behind, `Bin (the original's Windows programs), Content (mods, the PC installer and profiles), 3 more`, each reason and the
/// count said in the language of `strings`; the names stay. The items are cut at the commas outside the brackets.
fn skipped_list(strings: &StringTable, text: &str) -> String {
    let mut items = Vec::new();
    let (mut depth, mut start) = (0_usize, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                items.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    items.push(&text[start..]);
    let said: Vec<String> = items
        .into_iter()
        .map(|item| {
            let item = item.trim();
            match item.split_once(" (") {
                Some((name, rest)) if rest.ends_with(')') => {
                    let reason = say_at(strings, &rest[..rest.len() - 1], 0);
                    format!("{name} ({reason})")
                }
                _ => say_at(strings, item, 0).into_owned(),
            }
        })
        .collect();
    said.join(", ")
}

fn say_at<'a>(strings: &StringTable, text: &'a str, depth: usize) -> Cow<'a, str> {
    if let Some(said) = one(strings, text, depth) {
        return Cow::Owned(said);
    }
    if !text.contains('\n') {
        return Cow::Borrowed(text);
    }
    // A text of several lines: a template may span some of them, the others stand alone.
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    'next: while i < lines.len() {
        for j in (i + 1..=lines.len()).rev() {
            if let Some(said) = one(strings, &lines[i..j].join("\n"), depth) {
                out.push(said);
                i = j;
                continue 'next;
            }
        }
        out.push(lines[i].to_owned());
        i += 1;
    }
    Cow::Owned(out.join("\n"))
}

/// `text`, one of our messages, in the language of `strings`; as it is when no template of [`MESSAGES`] fits it or when `strings` has no line for it.
#[must_use]
pub fn say<'a>(strings: &StringTable, text: &'a str) -> Cow<'a, str> {
    let said = if strings.is_empty() || text.is_empty() {
        Cow::Borrowed(text)
    } else {
        say_at(strings, text, DEPTH)
    };
    crate::pad_words::of_line(text, said)
}

/// What a server that nobody plays on said in the chat, in the language of `strings` (T10-209): its sentences about votes and no others,
/// and the names in them as they are.
pub fn say_of_a_server<'a>(strings: &StringTable, text: &'a str) -> Cow<'a, str> {
    let votes = catalog().filter(|(key, _)| key.starts_with("SS2RSMsg.Vote"));
    one_of(votes, strings, text, 0).map_or(Cow::Borrowed(text), Cow::Owned)
}

/// Every text of `list` (a screen drawn in plain fallback form: the single player setup, the level picker) in the language of `strings`.
pub fn say_list(strings: &StringTable, list: &mut crate::draw::DrawList) {
    if strings.is_empty() && !crate::pad_words::playstation() {
        return;
    }
    for run in list.texts.iter_mut().chain(list.titles.iter_mut()) {
        let said = match say(strings, &run.text) {
            Cow::Owned(said) => Some(said),
            Cow::Borrowed(_) => None,
        };
        if let Some(said) = said {
            run.text = Cow::Owned(said);
        }
    }
}

/// Whether a template of [`MESSAGES`] fits `text` (a line or the run of lines of a message): the test that a producer's sentence is in the catalog.
#[must_use]
pub fn is_known(text: &str) -> bool {
    catalog().any(|(_, english)| fit(english, text).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn german() -> StringTable {
        crate::l10n::own_table("deu")
    }

    #[test]
    fn a_sentence_with_holes_is_said_with_what_it_held() {
        let table = german();
        let said = say(&table, "Cannot load: there is no saved game");
        assert!(said.starts_with("Laden nicht möglich"), "{said}");
        assert!(said.contains("kein Spielstand"), "{said}");
        // Nothing in the table, or no template: as written.
        assert_eq!(say(&StringTable::new(), "Cannot load: x"), "Cannot load: x");
        assert_eq!(say(&table, "A line nobody wrote"), "A line nobody wrote");
    }

    #[test]
    fn a_list_of_addresses_has_its_joining_word_said_too() {
        let table = german();
        let said = say(
            &table,
            "Friends on your network join with 10.0.0.2:25600 or 10.0.0.3:25600 or 10.0.0.4:25600",
        );
        assert!(
            said.contains("10.0.0.2:25600 oder 10.0.0.3:25600 oder 10.0.0.4:25600"),
            "{said}"
        );
        assert!(!said.contains(" or "), "{said}");
    }

    /// T10-217: the players page says both addresses; the part about the internet stayed English.
    #[test]
    fn the_address_for_the_internet_is_said_after_the_list_too() {
        let line = "Hosting. Others join at 10.0.0.2:25600 or 10.0.0.3:25600, over the internet at 203.0.113.2:25600";
        for (folder, end) in [
            (
                "deu",
                "10.0.0.2:25600 oder 10.0.0.3:25600, über das Internet unter 203.0.113.2:25600",
            ),
            (
                "rus",
                "10.0.0.2:25600 или 10.0.0.3:25600, через интернет: 203.0.113.2:25600",
            ),
        ] {
            let table = crate::l10n::own_table(folder);
            let said = say(&table, line);
            assert!(said.ends_with(end), "{said}");
        }
        assert_eq!(say(&StringTable::new(), line), line);
    }

    #[test]
    fn the_lines_of_a_banner_are_said_one_by_one_or_as_the_run_a_template_spans() {
        let table = german();
        let text = "Hosting on UDP port 25600\nThe router's outside address 100.64.0.1 is not a public one (your provider shares it), so a port cannot be forwarded.\nRun: ngrok tcp 25600  (docs/COOP.md)";
        let said = say(&table, text);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 3, "{said}");
        assert!(
            lines[0].contains("25600") && !lines[0].contains("Hosting"),
            "{said}"
        );
        assert!(
            lines[1].contains("100.64.0.1") && !lines[1].contains("provider"),
            "{said}"
        );
    }

    #[test]
    fn everything_the_address_module_writes_is_in_the_catalog() {
        use crate::coop_addr::*;
        use std::net::Ipv4Addr;
        let near = [Ipv4Addr::new(10, 0, 0, 2), Ipv4Addr::new(10, 0, 0, 3)];
        let public = Some((Ipv4Addr::new(203, 0, 113, 9), 25600));
        let mut texts = vec![
            join_line(&near, 25600),
            join_line(&[], 25600),
            banner_line(&near, 25600),
            banner_line(&[], 25600),
            invite_line(&near, 25600, public),
            invite_line(&[], 25600, None),
            internet_note(25600),
            router_searching_line(25600),
            router_public_line(Ipv4Addr::new(203, 0, 113, 9), 25600),
            router_failed_line("No router answered", 25600),
            router_shared_line(Ipv4Addr::new(100, 64, 1, 2), 25600),
        ];
        for e in [
            AddressError::Empty,
            AddressError::BadPort,
            AddressError::BadCharacter,
            AddressError::Malformed,
        ] {
            texts.push(e.text().to_owned());
        }
        for raw in [
            "cannot resolve the name",
            "Refused: the server is newer (protocol 0.3, this build speaks 0.2)",
            "Refused: no reason",
            "cannot open a UDP socket",
        ] {
            texts.push(explain_end(raw));
        }
        for reason in [
            "no answer from the host",
            "someone is already using that name",
            "that name cannot be used",
            "the server is full",
            "the server is newer (protocol 0.3, this build speaks 0.2): update this game",
            "the server is older (protocol 0.1, this build speaks 0.2): the host needs to update",
            "the server is newer: update this game",
            "the builds report the same protocol version but disagree about the message formats",
            "you are banned",
            "something else",
        ] {
            texts.push(refused_text(reason, "10.0.0.5:25600"));
        }
        texts.push(host_port_problem(25601));
        texts.push(lookup_failed_text("friend.example:25600"));
        texts.push(locked_out_text(30));
        texts.push(locked_out_text(1));
        texts.push(refused_text(
            "too many wrong passwords: try again in 30 seconds",
            "10.0.0.5:25600",
        ));
        for own in [&[][..], &["Renovation".to_owned(), "Extra".to_owned()]] {
            texts.push(mods_differ_text(own));
        }
        for reason in [
            "the host stopped",
            "the host stopped answering",
            "banned",
            "left",
            ANOTHER_VERSION_OF_THE_LEVEL,
            "kicked: afk",
            "kicked: you did nothing for 20 minutes",
            "kicked: the other players voted you out",
            "kicked: the other players voted you out. Try again in 7 min",
            "weird",
        ] {
            texts.push(lost_text(reason));
        }
        for text in texts {
            assert!(is_known(&text), "{text}");
        }
    }

    #[test]
    fn the_addresses_of_a_join_line_are_kept_when_it_is_said_in_german() {
        let table = german();
        let line = crate::coop_addr::join_line(&[std::net::Ipv4Addr::new(10, 0, 0, 2)], 25600);
        let said = say(&table, &line);
        assert_eq!(
            said,
            "Freunde in deinem Netzwerk treten bei mit 10.0.0.2:25600"
        );
        let said = say(
            &table,
            "Different version: the host is newer (protocol 0.3, this build speaks 0.2). Update this game",
        );
        assert_eq!(
            said,
            "Andere Version: Der Gastgeber ist neuer (protocol 0.3, this build speaks 0.2). Aktualisiere dieses Spiel"
        );
    }

    #[test]
    fn the_catalog_is_well_formed() {
        let all: Vec<_> = catalog().collect();
        for (i, (key, english)) in all.iter().enumerate() {
            assert!(
                ["SS2RSMsg.", "SS2RSImport.", "SS2RSTrouble."]
                    .iter()
                    .any(|p| key.starts_with(p)),
                "{key}"
            );
            assert!(
                all[i + 1..].iter().all(|(k, e)| k != key && e != english),
                "{key} appears twice"
            );
            let (head, holes) = parts(english);
            // A text that is one hole would fit anything, and two holes side by side cannot be told apart.
            assert!(
                !(head.is_empty() && holes.len() == 1 && holes[0].1.is_empty()),
                "{key}"
            );
            for (name, tail) in holes.iter().take(holes.len().saturating_sub(1)) {
                assert!(!tail.is_empty(), "{key}: {{{name}}} is followed by a hole");
            }
        }
    }

    /// T10-227: advice names a row of the options by the name the row has, and a key of the phone's keyboard by what stands on it.
    #[test]
    fn advice_names_the_options_and_keys_as_they_are_labelled() {
        let detail = "VideoOptions.opslTextureSize.Name=Texture detail";
        let scale = "SS2RSOptions.Row.render_scale=Render scale";
        let resolution = "VideoOptions.opslResolution.Name=Resolution";
        let named: &[(&str, &[&str])] = &[
            ("SS2RSMsg.NoRoom", &[detail]),
            ("SS2RSMsg.LessSmoothing", &[detail, resolution]),
            ("SS2RSMsg.SmallerPicture", &[resolution]),
            ("SS2RSMsg.NoRoomForPicture", &[detail, resolution]),
            ("SS2RSTrouble.PhoneGraphicsStopped", &[detail, scale]),
            ("SS2RSTrouble.LastMemory", &[detail]),
        ];
        for language in ["", "deu", "rus"] {
            let table = crate::l10n::own_table(language);
            for (key, rows) in named {
                let (_, english) = catalog().find(|(k, _)| k == key).expect(key);
                let text = table.translate(&format!("{key}={english}")).to_lowercase();
                for row in *rows {
                    let row = table.translate(row).to_lowercase();
                    assert!(text.contains(&row), "{language} {key}: {row} in {text}");
                }
            }
            let enter = table.translate("SS2RSMsg.KeyEnter=ENTER");
            for key in [
                "SS2RSPanel.TypingTouch",
                "SS2RSPanel.TextRowTouch",
                "SS2RSPanel.Hint.player_name_touch",
            ] {
                let text = table.translate(&format!("{key}=ENTER")).into_owned();
                assert!(text.contains(&*enter), "{language} {key}: {text}");
            }
        }
    }

    #[test]
    fn a_servers_votes_are_said_in_the_players_language_and_its_names_are_kept() {
        let table = crate::l10n::own_table("rus");
        assert_eq!(
            say_of_a_server(
                &table,
                "Throw just now out? 1 of 2 votes. To agree, write !kick just now"
            ),
            "Исключить игрока just now? Голосов: 1 из 2. Чтобы согласиться, напишите !kick just now"
        );
        // Nothing but votes: another line stays as it was written.
        assert_eq!(say_of_a_server(&table, "2 days ago"), "2 days ago");
    }

    /// T10-194: a sentence of the catalog is said in Russian with its holes in place and its words kept (`ngrok tcp`), and every language
    /// leaves the addresses of a join line as they are.
    #[test]
    fn a_sentence_is_said_in_russian_with_what_it_held() {
        let table = crate::l10n::own_table("rus");
        let said = say(&table, "Cannot load: there is no saved game");
        assert_eq!(said, "Не удалось загрузить: нет сохранения");
        let line = crate::coop_addr::join_line(
            &[
                std::net::Ipv4Addr::new(10, 0, 0, 2),
                std::net::Ipv4Addr::new(10, 0, 0, 3),
            ],
            25600,
        );
        assert_eq!(
            say(&table, &line),
            "Друзья в вашей сети подключаются так: 10.0.0.2:25600 или 10.0.0.3:25600"
        );
        let note = crate::coop_addr::internet_note(25600);
        let said = say(&table, &note);
        assert!(said.ends_with("ngrok tcp 25600"), "{said}");
        assert_eq!(say(&table, "A line nobody wrote"), "A line nobody wrote");
    }

    #[test]
    fn every_message_has_its_german_line_with_the_same_holes() {
        for (language, text) in [
            ("German", include_str!("own_deu.txt")),
            ("Russian", include_str!("own_rus.txt")),
        ] {
            every_message_has_a_line_with_the_same_holes(language, text);
        }
    }

    fn every_message_has_a_line_with_the_same_holes(language: &str, german: &str) {
        let holes = |text: &str| {
            let mut names: Vec<String> = parts(text)
                .1
                .into_iter()
                .map(|(n, _)| n.to_owned())
                .collect();
            names.sort();
            names.dedup();
            names
        };
        for (key, english) in catalog().chain([&OR]).chain(crate::trouble_texts::WORDS) {
            let line = german
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{key}=")))
                .unwrap_or_else(|| panic!("{key} has no {language} line"));
            let line = line.replace("\\n", "\n");
            assert_eq!(holes(&line), holes(english), "{language} {key}");
            assert_ne!(&line, english, "{language} {key} is not translated");
        }
    }
}
