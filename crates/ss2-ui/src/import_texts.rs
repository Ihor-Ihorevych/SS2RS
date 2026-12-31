//! What the game-data import says to a player (T10-195): the screens of `import_screen` and the sentences the app's import flow and `ss2-import` give them.
//!
//! Each sentence is a template of English text with `{name}` holes and a key of ours, `SS2RSImport.*`, which `own_deu.txt` and `own_rus.txt` answer; it is
//! said in the language in force where it is shown, by the same matching as the messages of [`crate::own_text`] (which takes this list in too). The screens'
//! own texts are written once here and used by `import_screen`; the app and `ss2-import` write theirs in English, and a test of `ss2-app` checks that each
//! of their sentences fits one of these.
//!
//! **Stand-in:** the lines of the folder check that name a file or a finding (`ERROR: ...`) and what the system says in a hole (`{reason}`) stay as they are.

/// `SS2RSImport.Title`.
pub const TITLE: &str = "Serious Sam 2 needs your game files";
/// `SS2RSImport.BodyPlain`.
pub const BODY_PLAIN: &str = "SS2RS does not come with the game: it plays your own copy of Serious Sam 2 for the PC. Put your install folder (the one that holds All_PC_01.gro and the other .gro files) on this device or on a memory card, unpacked or as one zip file in a folder of its own. Then tap Choose game folder and pick it. The archives the game reads (about 3 GB) are copied into the app once; nothing leaves the device. You can leave and come back: what is already copied is kept.";
/// `SS2RSImport.BodyNeeded`.
pub const BODY_NEEDED: &str = "SS2RS plays your own copy of Serious Sam 2 for the PC. Copy your Serious Sam 2 folder (the one that holds All_PC_01.gro) to this phone or its memory card, unpacked, for example as {folder} next to DCIM and Download, then tap Allow access and switch it on. The game is found and played from there. A zip file of the folder is found too and unpacked into the app (about 3 GB). Or tap Choose game folder and pick it: that copies the archives into the app.";
/// `SS2RSImport.BodyGranted`.
pub const BODY_GRANTED: &str = "SS2RS plays your own copy of Serious Sam 2 for the PC. Copy your Serious Sam 2 folder (the one that holds All_PC_01.gro) to this phone or its memory card, unpacked, for example as {folder} next to DCIM and Download, then tap Look for the folder again. The game is found and played from there. A zip file of the folder is found too and unpacked into the app (about 3 GB). Or tap Choose game folder and pick it: that copies the archives into the app.";
/// `SS2RSImport.UnfinishedCopy`.
pub const UNFINISHED_COPY: &str = "The copy from \"{name}\" was not finished: tap Continue copying, and it goes on where it stopped.";
/// `SS2RSImport.LastPick`.
pub const LAST_PICK: &str = "Last time you picked \"{name}\": Import again uses it.";
/// `SS2RSImport.ModsToo` (T03-150): on the welcome page, one sentence.
pub const MODS_TOO: &str = "Mods in the folder are copied too.";
/// `SS2RSImport.CopyPatch` (T03-150): the patch level of the copy the app has already, before the player copies again.
pub const COPY_PATCH: &str = "Your copy is at patch level {level}.";
/// `SS2RSImport.CopyNoPatch`.
pub const COPY_NO_PATCH: &str = "Your copy has no patch.";
/// `SS2RSImport.FolderPatch` (T03-150): the patch level of the folder that is copied, on the progress page.
pub const FOLDER_PATCH: &str = "The folder is at patch level {level}.";
/// `SS2RSImport.FolderNoPatch`.
pub const FOLDER_NO_PATCH: &str = "The folder has no patch.";
/// `SS2RSImport.WillRemove` (T03-150): on the progress page when the end of the copy will take files of the old copy away.
pub const WILL_REMOVE: &str =
    "Files of your old copy that this folder does not have are removed at the end.";
/// `SS2RSImport.SavedMods` (T03-150): the page that ends a copy in which a mod was left behind.
pub const SAVED_MODS: &str = "Saved, but not every mod was copied";
/// `SS2RSImport.ModsNotCopied`.
pub const MODS_NOT_COPIED: &str = "These mods were not copied: {mods}.";
/// `SS2RSImport.PickTitle`.
pub const PICK_TITLE: &str = "Choose the folder";
/// `SS2RSImport.PickBody`.
pub const PICK_BODY: &str = "Pick the folder of your Serious Sam 2 install, the one that holds All_PC_01.gro, in the screen that opened. Android 11 and newer do not let an app use the top of the storage or the Download folder itself: put the install in a folder of its own first. If nothing opened, tap Cancel and try again.";
/// `SS2RSImport.Looking`.
pub const LOOKING: &str = "Looking at the folder...";
/// `SS2RSImport.Checking`.
pub const CHECKING: &str = "Checking the copy...";
/// `SS2RSImport.CheckingNote`.
pub const CHECKING_NOTE: &str = "It reads every archive, which takes a moment.";
/// `SS2RSImport.Stopped`.
pub const STOPPED: &str = "The import stopped";
/// `SS2RSImport.Saved`.
pub const SAVED: &str = "Saved. Starting...";
/// `SS2RSImport.CopyingTitle`.
pub const COPYING_TITLE: &str = "Copying your game";
/// `SS2RSImport.StopAsk`.
pub const STOP_ASK: &str = "Stop the copy?";
/// `SS2RSImport.StopNote`.
pub const STOP_NOTE: &str = "It can be continued later.";
/// `SS2RSImport.KeepOpen`.
pub const KEEP_OPEN: &str =
    "Keep the app open. If the copy is stopped, the next one goes on from there.";
/// `SS2RSImport.Allow`.
pub const B_ALLOW: &str = "Allow access to all files";
/// `SS2RSImport.Rescan`.
pub const B_RESCAN: &str = "Look for the folder again";
/// `SS2RSImport.Pick`.
pub const B_PICK: &str = "Choose game folder";
/// `SS2RSImport.Again`.
pub const B_AGAIN: &str = "Import again";
/// `SS2RSImport.ContinueCopy`.
pub const B_CONTINUE: &str = "Continue copying";
/// `SS2RSImport.TypePath`.
pub const B_TYPE_PATH: &str = "Type a path";
/// `SS2RSImport.Quit`.
pub const B_QUIT: &str = "Quit";
/// `SS2RSImport.Retry`.
pub const B_RETRY: &str = "Try again";
/// `SS2RSImport.Back`.
pub const B_BACK: &str = "Back";
/// `SS2RSImport.Stop`.
pub const B_STOP: &str = "Stop";
/// `SS2RSImport.GoOn`.
pub const B_GO_ON: &str = "Go on";
/// `SS2RSImport.BackToMenu`.
pub const B_BACK_TO_MENU: &str = "Back to Menu";

/// The key and the English text of every sentence of the import screens.
pub const MESSAGES: &[(&str, &str)] = &[
    ("SS2RSImport.Title", TITLE),
    ("SS2RSImport.BodyPlain", BODY_PLAIN),
    ("SS2RSImport.BodyNeeded", BODY_NEEDED),
    ("SS2RSImport.BodyGranted", BODY_GRANTED),
    ("SS2RSImport.UnfinishedCopy", UNFINISHED_COPY),
    ("SS2RSImport.LastPick", LAST_PICK),
    ("SS2RSImport.ModsToo", MODS_TOO),
    ("SS2RSImport.CopyPatch", COPY_PATCH),
    ("SS2RSImport.CopyNoPatch", COPY_NO_PATCH),
    ("SS2RSImport.FolderPatch", FOLDER_PATCH),
    ("SS2RSImport.FolderNoPatch", FOLDER_NO_PATCH),
    ("SS2RSImport.WillRemove", WILL_REMOVE),
    ("SS2RSImport.SavedMods", SAVED_MODS),
    ("SS2RSImport.ModsNotCopied", MODS_NOT_COPIED),
    ("SS2RSImport.PickTitle", PICK_TITLE),
    ("SS2RSImport.PickBody", PICK_BODY),
    ("SS2RSImport.Looking", LOOKING),
    ("SS2RSImport.Checking", CHECKING),
    ("SS2RSImport.CheckingNote", CHECKING_NOTE),
    ("SS2RSImport.Stopped", STOPPED),
    ("SS2RSImport.Saved", SAVED),
    ("SS2RSImport.CopyingTitle", COPYING_TITLE),
    ("SS2RSImport.StopAsk", STOP_ASK),
    ("SS2RSImport.StopNote", STOP_NOTE),
    ("SS2RSImport.KeepOpen", KEEP_OPEN),
    ("SS2RSImport.Allow", B_ALLOW),
    ("SS2RSImport.Rescan", B_RESCAN),
    ("SS2RSImport.Pick", B_PICK),
    ("SS2RSImport.Again", B_AGAIN),
    ("SS2RSImport.ContinueCopy", B_CONTINUE),
    ("SS2RSImport.TypePath", B_TYPE_PATH),
    ("SS2RSImport.Quit", B_QUIT),
    ("SS2RSImport.Retry", B_RETRY),
    ("SS2RSImport.Back", B_BACK),
    ("SS2RSImport.Stop", B_STOP),
    ("SS2RSImport.GoOn", B_GO_ON),
    ("SS2RSImport.BackToMenu", B_BACK_TO_MENU),
    ("SS2RSImport.Ready", "Getting ready..."),
    ("SS2RSImport.CopyingFile", "Copying file {shown} of {total}"),
    ("SS2RSImport.Of", "{done} of {total}"),
    (
        "SS2RSImport.OfResumed",
        "{done} of {total} ({n} already there from before)",
    ),
    ("SS2RSImport.Copied", "{bytes} copied"),
    (
        "SS2RSImport.CopiedResumed",
        "{bytes} copied ({n} already there from before)",
    ),
    ("SS2RSImport.Pace", "{rate} a second"),
    (
        "SS2RSImport.PaceLess",
        "{rate} a second, less than a minute left",
    ),
    (
        "SS2RSImport.PaceMinute",
        "{rate} a second, about a minute left",
    ),
    (
        "SS2RSImport.PaceMinutes",
        "{rate} a second, about {n} minutes left",
    ),
    (
        "SS2RSImport.PaceHour",
        "{rate} a second, about an hour or more left",
    ),
    (
        "SS2RSImport.NotCopied",
        "Not copied, because the engine does not read them: {skipped}.",
    ),
    ("SS2RSImport.SkipBin", "the original's Windows programs"),
    (
        "SS2RSImport.SkipContent",
        "the editor files, loose levels and profiles",
    ),
    // The mods an import leaves behind (T03-061); `ss2_import::plan::LeftReason::text` has the English.
    (
        "SS2RSImport.SkipModNative",
        "a mod that needs program code this game cannot run",
    ),
    ("SS2RSImport.SkipModNone", "a mod without an archive"),
    (
        "SS2RSImport.SkipModBad",
        "a mod whose .mod file cannot be used",
    ),
    ("SS2RSImport.SkipModMany", "a mod with too many files"),
    (
        "SS2RSImport.SkipModName",
        "a mod with a file name that cannot be copied safely",
    ),
    (
        "SS2RSImport.SkipModSpace",
        "a mod that does not fit the storage",
    ),
    (
        "SS2RSImport.SkipModFailed",
        "a mod that could not be copied",
    ),
    ("SS2RSImport.SkipHelp", "the manual"),
    ("SS2RSImport.SkipTemp", "scratch files"),
    ("SS2RSImport.SkipOther", "not read by the engine"),
    ("SS2RSImport.SkipLog", "a log of the PC game"),
    ("SS2RSImport.SkipFile", "not a game archive"),
    ("SS2RSImport.More", "{n} more"),
    (
        "SS2RSImport.UnfinishedAsk",
        "The copy of the game's files was not finished. Continue?",
    ),
    (
        "SS2RSImport.NotFound",
        "The game was not found on this phone. Copy your Serious Sam 2 folder, the one that holds All_PC_01.gro, or a zip file of it to the phone, then tap Look for the folder again.",
    ),
    (
        "SS2RSImport.PickerFailed",
        "The folder picker could not be opened ({reason}).",
    ),
    (
        "SS2RSImport.PickerFailedHint",
        "Try again. If it keeps failing, put the install in the app's game-data folder with a file manager or adb.",
    ),
    (
        "SS2RSImport.Forgotten",
        "The folder you picked before can no longer be read.",
    ),
    ("SS2RSImport.ChooseAgain", "Choose the folder again."),
    (
        "SS2RSImport.SettingsFailed",
        "The settings page did not open. Open Settings, Apps, this app, Permissions, Files and media, and allow all files; or choose a game folder below.",
    ),
    (
        "SS2RSImport.PickerNone",
        "The folder picker did not give a folder ({reason}).",
    ),
    (
        "SS2RSImport.PickerNoneHint",
        "Try again and pick the folder that holds All_PC_01.gro.",
    ),
    (
        "SS2RSImport.NoAnswer",
        "The check of the copy stopped without an answer.",
    ),
    ("SS2RSImport.TryAgainHint", "Try again."),
    (
        "SS2RSImport.CancelledNote",
        "Cancelled. What is already copied is kept; choosing the folder again goes on from there.",
    ),
    (
        "SS2RSImport.DamagedHint",
        "Tap Try again: {files} will be copied once more. If it is damaged again, the file in your own install may be damaged: copy it again from the original.",
    ),
    (
        "SS2RSImport.NotComplete",
        "This is not a complete install of the game. Check that every .gro file of your own Serious Sam 2 install is in the folder, and choose it again.",
    ),
    (
        "SS2RSImport.CheckFailed",
        "The check of the copy could not start ({e}).",
    ),
    ("SS2RSImport.RestartHint", "Restart the app."),
    (
        "SS2RSImport.FromMenu",
        "Choose the folder of your Serious Sam 2 install to copy it into the app.",
    ),
    (
        "SS2RSImport.Found",
        "Serious Sam 2 found: the install looks complete",
    ),
    ("SS2RSImport.UsableOne", "Usable, with 1 warning"),
    ("SS2RSImport.Usable", "Usable, with {w} warnings"),
    (
        "SS2RSImport.CannotOne",
        "This folder cannot be used: 1 error",
    ),
    (
        "SS2RSImport.Cannot",
        "This folder cannot be used: {e} errors",
    ),
    (
        "SS2RSImport.Archives",
        "Archives: {found} found, {readable} readable",
    ),
    ("SS2RSImport.PatchNone", "Patch level: none found"),
    // T10-199: the problems a check of the folder finds, and what to do about them (`ss2_vfs::check_install`).
    ("SS2RSImport.Error", "ERROR: {why}"),
    ("SS2RSImport.Warning", "WARNING: {why}"),
    ("SS2RSImport.Note", "NOTE: {why}"),
    ("SS2RSImport.Patch", "Patch level: {level}"),
    ("SS2RSImport.NoFolder", "the folder {dir} does not exist"),
    (
        "SS2RSImport.NoFolderHint",
        "Check the spelling of the path, or give the folder that holds All_PC_01.gro.",
    ),
    ("SS2RSImport.IsFile", "{dir} is a file, not a folder"),
    (
        "SS2RSImport.IsFileHint",
        "Give the folder that holds the .gro archives, for example the one that contains All_PC_01.gro.",
    ),
    ("SS2RSImport.NoGro", "no .gro archives in {dir}"),
    (
        "SS2RSImport.NoGroInner",
        "The archives are one level down: give the folder {dir} instead.",
    ),
    (
        "SS2RSImport.NoGroHint",
        "Choose the folder of the installed game, the one that holds All_PC_01.gro. If the game is not installed yet, install it first.",
    ),
    (
        "SS2RSImport.Packed",
        "The file {name} is a packed copy: unpack it, then choose the folder it was unpacked to.",
    ),
    (
        "SS2RSImport.Shortcut",
        "A shortcut cannot be followed. Right-click it, choose Open file location, and use that folder",
    ),
    (
        "SS2RSImport.FileChosen",
        "You chose the file {file}; its folder is used",
    ),
    (
        "SS2RSImport.Damaged",
        "{name} is damaged or is not a .gro archive ({error})",
    ),
    (
        "SS2RSImport.DamagedAdvice",
        "Copy the file again from the original install, or reinstall the game.",
    ),
    ("SS2RSImport.Missing", "{name} is missing"),
    (
        "SS2RSImport.MissingAdvice",
        "Reinstall the game, or copy the file back from the original install.",
    ),
    (
        "SS2RSImport.MissingMovie",
        "{name} is missing, so the cutscenes will not play",
    ),
    (
        "SS2RSImport.MissingMovieAdvice",
        "Copy the file back from the original install if you want the movies.",
    ),
    (
        "SS2RSImport.NoPatch",
        "no patch archives (Patch_*.gro) found: only the original release data is available",
    ),
    (
        "SS2RSImport.NoPatchAdvice",
        "Copy all the Patch_02_*.gro files from your install; without them the game data and behaviour differ from the patched game.",
    ),
    (
        "SS2RSImport.OldPatch",
        "the patch level {level} is older than 2.100 (build 800000), the newest the project has seen",
    ),
    (
        "SS2RSImport.OldPatchAdvice",
        "Update the game, or copy all the Patch_02_*.gro files of the newest patch into the folder",
    ),
    (
        "SS2RSImport.Foreign",
        "{name} is not part of the original game; it is loaded over the game data and can change it",
    ),
    (
        "SS2RSImport.ForeignAdvice",
        "If the game behaves differently from the original, move this file out of the folder.",
    ),
    (
        "SS2RSImport.FirstRun",
        "Choose the folder where Serious Sam 2 is installed",
    ),
    (
        "SS2RSImport.ChoiceDamaged",
        "The saved folder choice could not be read: choose the folder again",
    ),
    (
        "SS2RSImport.RememberedUnusable",
        "The folder you chose before no longer works ({dir}): choose it again",
    ),
    (
        "SS2RSImport.GivenData",
        "The folder given with --data does not work ({dir}): choose the folder again",
    ),
    (
        "SS2RSImport.GivenEnv",
        "The folder in SS2_DATA_DIR does not work ({dir}): choose the folder again",
    ),
    (
        "SS2RSImport.GivenFolder",
        "The folder does not work ({dir}): choose the folder again",
    ),
    (
        "SS2RSImport.PhoneUnusable",
        "The game's files in {dir} cannot be used ({reason}): copy them again",
    ),
    (
        "SS2RSImport.ErrUnreadable",
        "The folder could not be read ({what}: {reason}).",
    ),
    (
        "SS2RSImport.ErrNoArchives",
        "No Serious Sam 2 archives (.gro files) were found in that folder.",
    ),
    (
        "SS2RSImport.ErrPacked",
        "This folder holds a packed copy ({name}). Unpack it first with a file manager, then choose the unpacked folder.",
    ),
    (
        "SS2RSImport.ErrNotThisGame",
        "That folder has {n} .gro archive(s) but not All_PC_01.gro, so it does not look like Serious Sam 2.",
    ),
    (
        "SS2RSImport.ErrSpace",
        "Not enough free storage: {needed} are needed and {free} are free.",
    ),
    ("SS2RSImport.ErrSource", "Reading {file} failed: {reason}."),
    (
        "SS2RSImport.ErrFull",
        "The storage is full while writing {file} ({reason}).",
    ),
    ("SS2RSImport.ErrDest", "Writing {file} failed: {reason}."),
    (
        "SS2RSImport.ErrSize",
        "{file} was cut short or changed while it was copied ({got} of {expected} bytes).",
    ),
    (
        "SS2RSImport.ErrUnsafe",
        "The file name \"{name}\" cannot be copied safely.",
    ),
    ("SS2RSImport.ErrCancelled", "The copy was cancelled."),
    (
        "SS2RSImport.ErrWorker",
        "The copy could not start: {reason}.",
    ),
    (
        "SS2RSImport.HintCheck",
        "Check that the folder and its storage are still there, then try again: files that are already copied are kept.",
    ),
    (
        "SS2RSImport.HintChoose",
        "Choose the folder of your own Serious Sam 2 install: the one that holds All_PC_01.gro.",
    ),
    (
        "SS2RSImport.HintUnpacked",
        "The game is read from its unpacked folder, the one that holds All_PC_01.gro.",
    ),
    (
        "SS2RSImport.HintFree",
        "Free some storage, then try again: files that are already copied are kept.",
    ),
    (
        "SS2RSImport.HintDest",
        "Try again; if it keeps failing, restart the app.",
    ),
    (
        "SS2RSImport.HintUnsafe",
        "The folder holds a file the game does not know; choose the install folder itself.",
    ),
    (
        "SS2RSImport.HintCancelled",
        "Start again to continue: files that are already copied are kept.",
    ),
    ("SS2RSImport.HintWorker", "Restart the app and try again."),
];
