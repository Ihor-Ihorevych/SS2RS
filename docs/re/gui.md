# The menu system: screens, gadgets, links and the platform filter (T01-036)

- **Roadmap task:** T01-036 (feeds the UI tasks T10-xxx; focus and input rules need the oracle or a binary study)
- **Author:** @Ihor-Ihorevych/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for what is stored: the 99 screen layouts, their 845 gadgets (class, name, platform mask, text, font), the link gadgets and the menu graph they form, the underlay and overlay structure, the button bars and the platform filter (all `Menus/*.rsc`, `tools/re/menus_verify.py`; members from the files' own type tables); **medium** for the roles of unnamed members (positions, sizes, colours); **low** for how the engine lays out, skins and navigates the gadgets (focus order, repeat rules, animation) and for the button-type names: those are in `EngineGui.dll` and the game module, not in the data. Scope: `Content/SeriousSam2/Menus/*.rsc` (99 files), `rsc-ctl.md` for the container.

Prerequisites: `rsc-ctl.md` (the `.rsc` container, gadget classes, fonts), `localization.md` (`CTransString` keys), `fnt.md` (fonts), `tex.md` (images), `camera-view.md`, `player-rules.md`.

## Summary

- **A menu screen is a data file.** Each of the **99 `Menus/*.rsc`** has a root `CMenuScreenLayout`: `.1` the **screen class** (an identifier such as `CMainMenu`, `CMSOptionsSelection`, `SInGameMenu`: the name that game code uses to open the screen; **the class is not unique to a file**: 6 classes have two or three layouts, for example `CMSExtras` (`CMSExtras.rsc` and `CCreditsMenuScreen.rsc`), `SInGameMenu` (`CMSInGameMenu.rsc`, `CMSCallAVote.rsc`), `SPopupMenuUnderlay` (three popup underlays), `SPopupMenuOk` and `CPopupMenuOkLarge` (with the abort-game popups) and `CMSCooperativeSettings` (with the item settings): a class names a **screen in code and its layout variants**), `.3` an **underlay** screen name and `.4` an **overlay** screen name (strings), and `.2` the list of **gadgets**. Screens are layered: **underlay** (the background: 75 use `CMSUnderlay`, 11 `CMSPopupMenuUnderlay`, 7 `CMSPopupMenuUnderlayLarge`, one the main menu underlay, one the text popup underlay, 4 none), the screen's own gadgets, and an **overlay** (73 use `CMSOverlay`, 26 none).
- **845 gadgets of 39 classes**, each with a name (`bbrButtonBar`, `lblCaption`, `lnkOptions`, `opslBloom`: the **prefix gives the kind**), a position and size, a text (key, default text, font, alignment), a colour, and a **platform mask**. The commonest: option select boxes 193, labels 187, images 106, buttons 97, button bars 78, **links 54**, image buttons 27, arrangers 26, slider boxes 15, integer select boxes 11, scroll lists 8, progress bars 5 (the rest are special: name entry, custom keys, save and load lists, server and match lists, render model, chapter list, loading background).
- **The menu flow is the link gadgets.** A **`CMenuGadgetLinkLayout`** (`.1` = the target screen's name) opens another screen. The 54 links form a small graph with **47 distinct targets**; the other screens (popups, underlays, overlays, loading, and the entry points) are opened by game code.
- **`EPlatform` is decoded here:** every gadget has a platform mask (`CMenuGadgetLayout.7`): **3 for 778 gadgets (both platforms), 1 for 55 and 2 for 12**. The mask-1 gadgets are PC-only (`lblCaptionPC`, `islMaxPlayersPC`, `btnAdvancedVideoOptions`, `lnkPlayDemos`, `lnkRecordDemo`, `lnkCustomizeButtons`, the video options `opslAnisotropy`, `opslBloom`, `opslHDRRendering`, `opslLightmapQuality`, `opslParallaxMapping`, `opslRefractions`, …); the mask-2 gadgets are Xbox-only (`btnXboxLive`, `lnkXboxLive`, `lblCaptionXbox`, `islMaxPlayersXbox`, `opslVoice`, `btnSystemLink`, `lstOptiMatchList`, …). **So bit 0 (value 1) is the PC and bit 1 (value 2) is the Xbox**; a gadget is shown on a platform whose bit is in its mask. This also explains the destruction masks (`destruction.md`): `0xFFFFFFFD` = every platform except the Xbox (the `PC` configurations) and `0xFFFFFFFE` = every platform except the PC (the `Xbox` ones).

## Evidence

`tools/re/menus_verify.py` (read-only, `SS2_DATA_DIR`; about 1 minute); the per-screen table and the link graph are `menus-tables.md` (generated):

- **Screens:** 99 of 99 are `CMenuScreenLayout` with 92 distinct screen classes (the per-layout table of `menus-tables.md`); 845 gadgets; 39 gadget classes; fonts used: `SeriousZurich` 441, `SeriousVerdana` 123, `SeriousVerdanaLarge` 87, `SeriousZurich2` 30, `Zurich` 22, `ZurichStandard` 14, `SeriousZurichSmall` 14, `SeriousZurichMainMenu` 10 (the names resolve to `.fnt` files: `fnt.md`).
- **Links:** 54 link gadgets, 47 distinct targets: **40 by screen class**, 6 only by **file name** (the link names the file stem, for example `CMSCustomizeKeys`, whose screen class has another name) and **1 not found** (`SMatchListDetailMenuScreen`: the install has `SSLMatchListDetailMenuScreen`). Targets are therefore **resolved by class first, then by file stem, case-insensitively**.
- **Entry points:** 48 screens are the target of no link: `CMainMenu`, the popups (`CPopupMenuYesNo`, `…YesNoTimed`, `…EnterText`, `…OkLarge`, `…PleaseWait`, …), the underlays and overlays (`CMSUnderlay`, `CMSOverlay`, `CMSMainMenuUnderlay`), loading (`CMSLoading`), the debug and demo screens and the online and Xbox Live screens: they are opened by game code.
- **Button bars:** 78 button-bar gadgets with two lists of 4 controller buttons each (156 lists): 456 of the entries have type 0 (an empty slot) and the used types are **1 (69), 2 (76), 8 (11) and 9 (12)** (`EMenuButtonType`; the names are not in the data: by the usual menu actions, 1 and 2 are probably accept and back).

## The menu graph (main paths)

```
CMainMenu (14 gadgets; underlay CMSMainMenuUnderlay)
  lnkSinglePlayer   -> SMSProfileSelection        lnkPlayDemos   -> CMSPlayDemo
  lnkOptions        -> CMSOptionsSelection        lnkProfileSettings -> SMSProfileSelection
  lnkSelectMod      -> CMSModSelection            lnkExtras      -> CMSExtras
CMSOptionsSelection -> CMSVideoOptions, CMSAudioOptions, CMSNetworkOptions, CMSGameOptions
CMSVideoOptions     (6 option boxes, 1 slider, 4 buttons; `btnAdvancedVideoOptions` is a button, opened by code, not a link: CMSAdvancedVideoOptions has 30 gadgets, 19 option boxes, 3 sliders)
SSingleplayerMenuScreen -> CMSLoadGame, SMSSelectDifficulty, SMSSelectLevel
CMSessionSettings   -> CMSCooperativeSettings, CMSCooperativeItemSettings, CMSDeathmatchSettings, CMSVotingSettings, SMSSelectSessionLevel
SInGameMenu (17 gadgets; popup underlay) -> SProfileOptionsMenuScreen, CMSOptionsSelection, CMSSaveGame, CMSLoadGame, CMSPlayerList (PC),
                    CMSOnlinePlayerList and CMSXboxLive (Xbox), CMSCallAVote, CMSRecordDemo
SProfileOptionsMenuScreen -> CMSCustomizeKeys, CMSAdvancedOptions, SMSChangeName, SMSControllerOptions
CMSExtras           -> CMSAchievements, CMSSelectEpisodeMovies (CMSExtras.rsc); CMSSelectMovie (the credits layout of the same class)
```

- **Settings screens are data too:** the option select boxes hold the **list of options** (a `CStaticStackArray` of 2 to 20 entries) and an index; the PC video screens carry at least 19 named quality settings (anisotropy, bloom, crumbs, dynamic shadows, filtering, geometry LOD, HDR rendering, LOD bias, lens flare quality, lightmap quality and size, 1.1 shaders only, parallax mapping, particle amount, reflection quality, refractions, …) that correspond to engine settings (T01-033); the audio screen has 4 sliders and 5 option boxes; the game options 9 option boxes.
- **The key bindings screen** (`CMSCustomizeKeys`) contains a **custom keys gadget** (`CMenuGadgetCustomKeysLayout`, 2 in the data); the **default key assignments are not in the layouts**, they are in the code (`console-config.md`, Key bindings).

## Reader invariants

1. Identify a screen by its **class name** (`CMenuScreenLayout.1`) **and file**: a class can have several layouts (6 do); resolve a link target by file stem first when it equals one, else by class, case-insensitive, choosing the layout by the code's rule (open question); an unresolved target (the one case) is an error to log, not a crash.
2. Draw in the order **underlay, screen gadgets, overlay**; the underlay and overlay names are screens too (`CMSUnderlay`, `CMSOverlay`).
3. **Filter gadgets by the platform mask**: a PC build shows gadgets whose mask has bit 0 (values 1 and 3) and hides those with value 2; this is how one layout serves both platforms.
4. Take text from `CTransString` (key, default text) and fonts by name; positions and sizes are in each gadget (a virtual canvas: `T10-017`).
5. Menu flow beyond the links (opening popups, returning to the previous screen, the in-game menu, the loading screen) is **code**; implement it from this graph plus the behaviour observed in the original.

## Test vector

`Menus/CMainMenu.rsc`: screen class `CMainMenu`, underlay `CMSMainMenuUnderlay`, overlay `CMSOverlay`, 14 gadgets, six links as in the graph above. `Menus/CMSExtras.rsc`: class `CMSExtras`, underlay `CMSUnderlay`, overlay `CMSOverlay`, 8 gadgets (`imgSam2Logo` image, `bbrButtonBar`, `lblCaption`, `lnkAchievements` → `CMSAchievements`, `btnSpecialThanks`, `btnCredits`, `lnkMovies` → `CMSSelectEpisodeMovies`, `arrArranger`), all with platform mask 3. `Menus/CMSAdvancedVideoOptions.rsc`: 30 gadgets (19 option boxes), most with mask 1.

## Run time: what the binaries give (T01-078)

Read from the enumerations and strings of `Sam2Game.dll`; confidence **medium**.

- **Menu commands** (`MenuCommand`): `NONE` 0, `OK` 11, `BACK` 12, `LEFT` 13, `RIGHT` 14, `UP` 15, `DOWN` 16, `F1` to `F4` 21 to 24, `MOUSE1` 31, `MOUSE2` 32, wheel down 33, wheel up 34. So the "command 21" that opens the cheat screen is `F1`, and 31 is a left click.
- **Button bar types** (`EMenuButtonTypes`, shown names): 0 None, 1 Ok, 2 Back, 3 Left, 4 Right, 5 Up, 6 Down, 7 Menu, 8 to 11 F1 to F4, 12 Custom.
- **Menu sounds**: three files under `Content/SeriousSam2/Sounds/Menu/`, loaded together: `Move1.wav`, `Select2.wav`, `Back2.wav` (moving the focus, choosing, going back; when each plays is below). The menu music is a member of the layout database (`mld_pbsMenuMusic`).
- **Which layout a screen uses** when its class has several: the **file stem** the code opens picks the layout, and layouts may share a class (read, `menu-classes.md` section 3).
- **Popups are modal**: `BACK` is swallowed by the yes/no, ok, cancel and please-wait popups, and a please-wait or loading screen takes no input (`menu-classes-popups.md`).

## Run time: the screen's own input handling (T01-078)

Read in the unexported screen functions of `Sam2Game.dll` (command handler, per-frame update, focus navigation, menu sounds); the roles of the functions were matched by what they do, so confidence **medium**.

- **Which commands repeat.** `OK`, `BACK` and `F1` to `F4` act once per press. `LEFT`, `RIGHT`, `UP`, `DOWN` and the wheel also act on every key repeat of the input layer, and the gadget is told whether this is a repeat. So a slider has no repeat of its own: it moves at the input layer's repeat rate. That layer repeats a held command after one delay and then at a second, fixed period (both values not read).
- **Order of one command.** (1) On `MOUSE1` every usable gadget under the pointer is activated, with the `Select2` sound. (2) With a gadget focused, the sound is played by command, whether or not anything changes: `Select2` for `OK`, `Back2` for `BACK`, `Move1` for the four directions; a screen that takes a command for itself first is silent, as the main menu and the yes/no popups do with `BACK`. (3) The focused gadget may consume the command. (4) If the pointer is inside it, `MOUSE1` becomes `OK` and `MOUSE2` `BACK` for it. (5) `MOUSE2` otherwise goes to the screen as `BACK`. (6) A direction moves the focus; `BACK` on the top screen closes it.
- So a **mouse button acts as it goes down**: (1) and (4) are the handling of the press. In ours a mouse does so on the buttons of the menus (and their yes/no questions); the lists and the options screens still act on the release, where a press can begin a drag, and a finger always does.
- **Directional focus** is by geometry, not by list order. Among the other focusable gadgets, the candidates lie ahead of the focused one (measured between rectangle centres, the distance ahead above 0) and no more than **twice that distance** to the side; the nearest (straight-line distance) wins. With no candidate the search runs once more from a point beyond the opposite side of the screen, so the focus **wraps**.
- **Hover is focus.** When the pointer is over another focusable gadget it takes the focus (the old one gets lose-focus, the new one set-focus) and `Move1` plays.
- **Starting focus.** A screen that finds nothing focused takes the **last** focusable gadget of its list, which is in layout order (below, T01-197). Popups name their button (`menu-classes.md`). In the files' order the last focusable gadget is `btnQuit` on the main menu (`CMainMenu`) but `btnContinuePlaying` on the single player screen (T10-005b); ours therefore keeps the first item, except that the difficulty screen opens on the stored difficulty and the main menu on the row it was left on (T10-163). The right mouse button is `BACK` in ours too.
- **Menu sounds** play on 8 channels of the menu's own sound list; a ninth at once is dropped. A code switch can silence the command sounds.
- **How a gadget's state looks.** Text and textures are multiplied by the gadget's own colour and by a state colour: **half brightness** (grey 127) when not focused; when focused a **pulse** between white and grey 144, a sine of the uptime (period not read); a disabled value box is at a quarter (grey 63), while some button kinds draw disabled like unfocused. A click's pressed state was not found. Value boxes: `menu-gadget-members.md` section 7 (sliders stop at the ends, number and option boxes wrap).
- **Transitions.** None was found: the screen's update and drawing keep no timer or fade, and a new screen replaces the old one at once (its underlay and overlay screens are updated and drawn with it).
- **Canvas.** The developer grid of the menus draws guide lines at heights **94, 248 and 402** across a width of 640.

## Run time: the screen base (T01-197)

The unexported base of all menu screens (`CMenuScreen`), read as above; confidence **medium** (one static reading, nothing run) unless a line says otherwise.

- **The back stack is a chain of live screens.** Opening a screen tells the top one that it is covered (`OnUnsetCurrent`), remembers it in the new screen, makes the new one the top and calls its `OnSetCurrent`. `ExitMenuScreen` does the reverse: the leaving screen is freed with its underlay and overlay, and the **same object** that was below becomes the top again and gets `OnSetCurrent`. So going back returns to a screen **as it was left**: the focused gadget, the list position and the values on it are not rebuilt. When the last screen leaves, the menu is closed and its sound list suspended. One further routine closes the whole chain and reopens the same screen classes in the same order (its caller was not identified); only then are the screens new.
- **A screen name resolves to a class** by exact name; if there is no such class, the `S` of the name is replaced by `C` (`SPopupMenuYesNo` is the class `CPopupMenuYesNo`). The class must derive from `CMenuScreen`, otherwise `Invalid menu screen name` is logged and nothing opens. The layout is the one of the **name as given** (`menu-classes.md` section 3).
- **Gadgets** are made from the layout when the screen is created, **in the layout's list order**, then `PostCreate` runs. A gadget is found by its identifier (its name in the layout). It is **usable** when it is shown, its kind takes the focus and it is **enabled**; the screen enables and disables by name. A gadget that is not usable is passed over by the starting focus, the directions, the hover and clicks.
- **Setting the current gadget** by name does nothing for a gadget that is not usable or is already current; otherwise the old one gets lose-focus and the new one set-focus. A popup focuses the button its opener named this way.
- **Starting focus:** a screen that has no current gadget at a frame takes the **last usable one in layout order**, without a sound and without a set-focus event.
- **Screens that choose their own gadget.** Some set it each time they become the top screen (`OnSetCurrent`: among them the in-game menu, the single player and difficulty screens, the list screens such as load, save, level and profile selection), so they choose again on return. Others set it only when made (`PostCreate`: the main menu, the video options, the session and multiplayer settings) or not at all, and therefore come back on the gadget that was left. Which gadget each names was not read.
- **The pointer** is the menu's own, on a 640 x 480 canvas, moved by the mouse's movement and clamped to it. The hover rule (below) applies **only while the last input was the mouse**: any other command turns it off until the mouse moves or clicks again, so a resting pointer does not take the focus back from the keys.
- **A raised event is found by name.** A gadget that takes `OK` raises `<gadget>_OnClick` (a name entry also `<gadget>_OnCancel`); the handler is the method of that name on the **top screen**, looked up and called by name, after any listeners of the project have been told. A screen that raises an event of its own, as the popups do with `OnYes` or `OnNo`, **closes itself first** and then raises `<message>_<event>`, which therefore lands on the screen below (`menu-classes.md` section 4). That the two parts are joined by `_` follows from the handlers' names.
- **A link gadget** that takes `OK` opens the screen whose name is stored in the gadget's layout record, so a link needs no handler.
- **Underlay and overlay screens** are updated with their screen every frame; commands go to the top screen's own gadgets.
- **`syscmdNextGadget` and `PrevGadget`** step through the gadget list by named events; the code around them moves gadgets on a snapping grid, so they read as a developer's layout tool, not as player navigation (**low**).

## Open questions

- **Runtime behaviour** still open (the screen's input handling is above): the anchors and the arranger's placing (its stored members: `menu-gadget-members.md` section 6), the key-repeat delay and period, the pulse period. Which default binding list a new profile takes: `console-config.md`.
- The unnamed members of `CMenuGadgetLayout` (`.2`, `.3` positions and sizes, `.5` colour, `.6` a boolean) are treated as position, size, colour and visibility by their types.
- The in-game HUD elements (`SHudElementParams`, `rsc-ctl.md`) are a separate system from these menus.
