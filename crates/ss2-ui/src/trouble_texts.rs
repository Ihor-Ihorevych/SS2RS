//! What a player is told when the game cannot start, stops or crashed the last time (T10-214): the texts of `ss2-app`'s `failure.rs` and
//! `report.rs`, as templates of [`crate::own_text`]. They are shown outside the game's own screens (a text window on a PC, a dialog
//! of the phone), so they need no font of the game and no install: the translations are a part of the program.

/// Like [`crate::own_text::MESSAGES`], whose catalog these are a part of.
pub const MESSAGES: &[(&str, &str)] = &[
    ("SS2RSTrouble.CouldNotRun", "SS2RS could not run."),
    (
        "SS2RSTrouble.Stopped",
        "SS2RS has stopped because of an error.",
    ),
    ("SS2RSTrouble.ToDo", "What you can do:"),
    (
        "SS2RSTrouble.StartAgain",
        "Start SS2RS again. If it stops again, report it at {address}",
    ),
    (
        "SS2RSTrouble.Attach",
        "Attach the newest files from this folder to the report: {dir}",
    ),
    (
        "SS2RSTrouble.AttachWhich",
        "(ss2-app.log, and the crash-... files in its crashes folder)",
    ),
    (
        "SS2RSTrouble.SayWhat",
        "Say in the report what you did just before it stopped.",
    ),
    (
        "SS2RSTrouble.Public",
        "A report is public. Your user name and network addresses can stand in these files: take out what nobody should see.",
    ),
    (
        "SS2RSTrouble.NoGameFiles",
        "Do not attach any file of the game itself.",
    ),
    (
        "SS2RSTrouble.PressEnter",
        "Press Enter to close this window.",
    ),
    (
        "SS2RSTrouble.PhoneNoGraphics",
        "cannot start the renderer: {error}. SS2RS needs a graphics chip that draws with Vulkan or OpenGL ES 3. Look for a system update of the phone, which brings its graphics driver.",
    ),
    (
        "SS2RSTrouble.PhoneMemory",
        "cannot start the renderer: {error}. The phone has too little free memory for this. Close other apps and start SS2RS again.",
    ),
    (
        "SS2RSTrouble.PhoneGraphics",
        "cannot start the renderer: {error}. Start SS2RS again. If it stops again, look for a system update of the phone, which brings its graphics driver.",
    ),
    (
        "SS2RSTrouble.NoGraphics",
        "cannot start the renderer: {error}. SS2RS needs a graphics card that can draw with Vulkan or DirectX 12. Install the newest driver for your graphics card from its maker (NVIDIA, AMD or Intel), restart the computer and start SS2RS again.",
    ),
    (
        "SS2RSTrouble.NoPicture",
        "cannot start the renderer: {error}. The graphics card would not draw into the window. Install the newest driver for your graphics card from its maker (NVIDIA, AMD or Intel) and start SS2RS again. If you use a remote desktop, start it on the computer itself.",
    ),
    (
        "SS2RSTrouble.CardStopped",
        "cannot start the renderer: {error}. The graphics card stopped working. Update its driver and start SS2RS again.",
    ),
    (
        "SS2RSTrouble.CardMemory",
        "cannot start the renderer: {error}. The graphics card has too little memory for this. Close other programs, start SS2RS again and lower the resolution in the video options; if it still fails, install the newest driver for your graphics card.",
    ),
    (
        "SS2RSTrouble.PhoneGraphicsStopped",
        "The phone's graphics chip stopped working while the game ran, and the picture could not be brought back. {saves} If it happens again, lower the Texture detail and the Render scale in the video options. ({error})",
    ),
    (
        "SS2RSTrouble.GraphicsStopped",
        "The graphics card stopped working while the game ran, and the picture could not be brought back. This happens after a driver update or reset. {saves} If it happens again, install the newest driver for your graphics card from its maker (NVIDIA, AMD or Intel). ({error})",
    ),
    (
        "SS2RSTrouble.Saved",
        "Your game was saved just now: start SS2RS again and choose Continue.",
    ),
    (
        "SS2RSTrouble.NotSaved",
        "The game could not be saved just now; the save before it is kept. Start SS2RS again and choose Continue.",
    ),
    (
        "SS2RSTrouble.SavedHosted",
        "Your game was saved just now: start SS2RS again, host a game and load CO-OP QUICK SAVE from the pause menu.",
    ),
    (
        "SS2RSTrouble.NotSavedHosted",
        "The game could not be saved just now. Start SS2RS again.",
    ),
    ("SS2RSTrouble.JustStart", "Start SS2RS again."),
    (
        "SS2RSTrouble.LastCrash",
        "SS2RS crashed the last time you played.",
    ),
    (
        "SS2RSTrouble.LastHang",
        "SS2RS stopped responding the last time you played.",
    ),
    (
        "SS2RSTrouble.LastMemory",
        "The phone ran out of memory the last time you played, and Android closed SS2RS. Lower the Texture detail in the video options: that helps.",
    ),
    (
        "SS2RSTrouble.LastOther",
        "Something went wrong in SS2RS the last time you played.",
    ),
    (
        "SS2RSTrouble.SendIt",
        "Do you want to send a report, so that it can be fixed? It says which phone you have and what the game did. IP addresses are left out. You choose where it goes, for example our Telegram group: {group}",
    ),
    (
        "SS2RSTrouble.AskGroup",
        "The Telegram group of SS2RS is the place for questions, reports and talk.\n\nDoes something look wrong, or does the game run badly? Send a report: it says which phone you have and what the game did. IP addresses are left out, and you choose where it goes.",
    ),
    (
        "SS2RSTrouble.LinuxNoGraphics",
        "cannot start the renderer: {error}. SS2RS needs a graphics card that can draw with Vulkan. Install the Vulkan driver for your graphics card from the packages of your system (mesa-vulkan-drivers or vulkan-radeon for AMD and Intel, NVIDIA's own driver for NVIDIA) and start SS2RS again.",
    ),
    // The renderer's own errors, which stand in the sentences above (`ss2_render::RenderError`).
    (
        "SS2RSTrouble.ErrNoAdapter",
        "no suitable GPU adapter: {reason}",
    ),
    (
        "SS2RSTrouble.ErrNoRoom",
        "the graphics card has no room: {reason}",
    ),
    ("SS2RSTrouble.ErrLost", "GPU device lost: {reason}"),
];

/// The words of the phone's dialog: its buttons and what it says after one. They are asked for by [`word`] alone, since a text as
/// short as "Back" may stand anywhere.
pub const WORDS: &[(&str, &str)] = &[
    ("SS2RSTrouble.NotNow", "Not now"),
    ("SS2RSTrouble.Close", "Close"),
    ("SS2RSTrouble.Back", "Back"),
    ("SS2RSTrouble.Send", "Send report"),
    ("SS2RSTrouble.Group", "Open the group"),
    ("SS2RSTrouble.Chooser", "Send the SS2RS report"),
    ("SS2RSTrouble.SavedAs", "Saved as"),
    ("SS2RSTrouble.SendFailed", "The report could not be sent:"),
];

/// One of the [`WORDS`] in the language of `strings`; any other text as it is.
#[must_use]
pub fn word(strings: &crate::l10n::StringTable, english: &str) -> String {
    WORDS.iter().find(|(_, text)| *text == english).map_or_else(
        || english.to_owned(),
        |(key, _)| strings.translate(&format!("{key}={english}")).into_owned(),
    )
}
