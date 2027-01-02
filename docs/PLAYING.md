# Playing

`ss2-app` plays the campaign and every other level of your own Serious Sam 2 install, alone or [in co-op](COOP.md). What
works and what is still rough is in the [README](https://github.com/Ihor-Ihorevych/SS2RS#play-it); how to get the game
running is in [Install](user/install.md). This page has the start options, the controls, saving and what looks different.

## Starting

```text
ss2-app                              # menu: SINGLE PLAYER starts the campaign; CUSTOM LEVEL there lists every level
ss2-app --level 1_1_jungle           # straight into a level
ss2-app --data "D:/Games/Serious Sam 2" --level dm_dockingbay
ss2-app --forget-data                # forget the chosen game folder: the first-run wizard shows again
ss2-app --debug-shots                # debug: a red cross over everything where each shot hits or bursts
ss2-app --combo-weapons              # allow a different weapon in each hand (docs/WEAPONS.md)
ss2-app --level 7_7_mental --chapter Boss_Fight_Chapter   # start a level at one of its chapters (the last boss)
ss2-app --level dm_dockingbay --screenshot out.png --size 1920x1080   # offscreen picture, no window
ss2-app --level 3_2_chifang_city --screenshot hud.png --script 2 --hud --health 40 --armor 60 --weapon 6 --ammo 24 --hit -1,0,0,35   # with the HUD and given values
```

A level screenshot is framed with the game's own field of view (80 degrees across at 4:3, wider on wider screens) and,
without `--script`, runs the level's effects as long as their particles take to reach their full count (at least two
seconds, at most 30), so a smoke column that rises in the player's first seconds stands as tall as when they look at
it. `--eye X,Y,Z --look X,Y,Z` places the camera; it turns without roll, as the player's view does.

The game data folder is `--data`, else `SS2_DATA_DIR`, else the folder you chose in the **first-run wizard** the last
time; each is checked again at every start. When none of them is usable (the first start, or the folder moved), the
window first shows the wizard: it lists the installs it finds (Steam, the registry, common folders), or you type the
folder that holds `All_PC_01.gro`, it checks the folder and remembers it (`data_location.toml` next to
`settings.toml`). On the path screen Ctrl+V pastes a copied path (on Linux this needs `wl-clipboard`, `xclip` or `xsel`; on macOS too it is Ctrl+V). **Choose Game Folder...** on the main menu
shows the wizard again to pick another folder without restarting ("Back to Menu" keeps the current one), and
`ss2-app --forget-data` forgets the choice so that the wizard shows at the next start; see [First run](FIRST_RUN.md). `--data` skips the wizard. The level list also offers the built-in **Test room**. A level is named by its
folder (`1_1_jungle`, `dm_dockingbay`) or its world file name, in any case.

## Controls

| Action | Keyboard and mouse | Gamepad |
|---|---|---|
| Move | W A S D | left stick |
| Look | mouse, arrow keys | right stick |
| Fire / secondary fire / hand grenade | left / right / middle button, Right Ctrl / `/` / `.` | right trigger / left trigger / D-pad up |
| Use | E or F | X |
| Jump (walking), rise (flying) | Space | South (A / Cross) |
| Crouch, sink (flying) | Ctrl or C | B |
| Sprint ("Enable sprinting" in Options, Game: on unless switched off; in co-op the host's counts too), fly faster | Shift | left stick click |
| Sprint without holding the key: on / off (if "Enable sprinting" is on) | X | |
| Reload (the Colts) | R | |
| Netricsa | Tab | Back |
| View from behind | H | Y |
| Co-op: mark a place / chat / scoreboard (held) | G / T / F2 | D-pad down / D-pad right / right stick click |
| Weapon 1 to 9 | number keys (a key shared by two weapons toggles them) | |
| Next / previous weapon | mouse wheel up / down, `B` / `V` (on release) | right / left shoulder button |
| Toggle last weapon | not bound by default | |
| Switch walking / flying (a cheat: the level then gives no bonus) | L | not bound by default |
| Combo wielding on / off ("Combo weapons" in Options, Game: on unless switched off) | Z | D-pad left |
| Choose the left hand's weapon (with combo weapons) | hold Left Alt, then a number or the wheel | hold D-pad left, then a shoulder button |
| Pause menu (Resume, Save Game, Load Game, Options, Quit to Menu) | Esc, or the mouse's Back side button | Start |
| Quick save / quick load | F6 / F9 | through the pause menu |
| Screenshot | F12 | |

Every key and button can be changed in the options (Controls and Controller). A `bindings.toml` saved by an earlier version keeps what it says and is
given the buttons that are new, where they are free. A pad pulled out in play pauses the game. What each device does in the menus is in
[Navigation](NAVIGATION.md).

**On a touch screen** RUN is a switch: tap it to sprint, tap it again to stop. The button between the weapon arrows (there when "Combo weapons" is on)
gives you a second weapon and takes it away again; right after, and whenever the left hand's button is lit, the arrows choose what the left hand holds.
Options, Game options, Controls, **MOVE AND RESIZE BUTTONS** lets you drag every button and the stick to where you like them, and make each of them
smaller or bigger: tap one (it lights up), then tap **-** or **+**, or put two fingers on it and pinch. The size row above it still sizes them all together.
On the same screen **COMPACT** and **LARGE** lay all the buttons out at once, nearer the corners and smaller or farther and bigger, and you go on moving single buttons from there;
**UNDO** takes back the last of these (or of RESET), and CANCEL leaves everything as it was. The left-handed row mirrors any layout. A phone ticks under your finger when you press a button; the Controls
row **Touch button vibration** turns that off (it is also off when the phone's own touch vibration is).

The weapon keys can also be changed in `bindings.toml` next to `settings.toml`; the weapon list can be the original's
horizontal one at the top or the vertical one at the right edge (Options, Game, "Vertical weapons list", `--set
vertical_weapons_list=on`, or `vertical_weapons_list = true` in `settings.toml`); see [Weapons](WEAPONS.md).

**Options** (main menu and pause menu) opens a page of four, as in the original: **Game** (difficulty, speech and subtitles, combo weapons, sprinting, the weapons list, the crosshair; from there **Controls** and **Accessibility**), **Video** (display mode, resolution, quality, field of view; from there **Advanced video options**), **Audio** (the volumes) and **Network** (co-op). Arrow keys or the stick move and change values, Enter or Space applies a button, Esc goes back; the mouse works too. Most values apply at once; the display mode and the resolution wait for **Apply** and then ask "Keep these settings?" (Enter or YES keeps; Esc, NO or 15 seconds puts them back; the files keep the old mode until you keep the new one, so a game closed meanwhile starts as before). A change of mode or size is for the monitor the game is on, whose sizes the list shows, and the next start opens a fullscreen game on that monitor again; Borderless always has the screen's own size, so the Resolution row asks nothing there. The Game page has a **Language** row: our own texts (the first-run wizard, the menus and their labels, the options, the pickup and HUD messages, the co-op messages, and the phone's copy screens) come in German and Russian and a screen reads in one language (the names of levels, characters and weapons stay as the game writes them), the row shows each language by its own name (Deutsch, Русский, English), and the install's own tables and language folders are used when it has them; **auto** takes the language of the system, **english** keeps English. A **language edition** of the game (a Russian one, say) keeps its language files loose beside the `.gro` archives: the folders of `Content/SeriousSam2/Locales/`, its texts, fonts, voices and movies. The game reads them over the archives, so with the edition's language chosen (or picked by the system, or set in the install's own `Sam2.ini`) the texts, subtitles, voices and movies are the edition's; loose files that would change a level or a model (`.wld`, `.mdl`, `.ep`, `.rsc`, scripts, settings) are never read. On a phone, copying the game's files brings these along; if you copied before, choose the game's folder again and only the missing language files are copied (the archives are not). A loose file that cannot be read is skipped with a line in the log and the archive's is used; `ss2-doctor <folder>` says which language files the game reads, by folder and count. What is chosen is saved in `settings.toml` and `options.toml` next to it. See [the settings screen](SETTINGS_SCREEN.md).

The mouse is captured while you play; after switching to another window, click to take it back.

## Saving

**F6** saves and **F9** loads the quick save, as in the original. **Save Game** and **Load Game** in the pause menu (and **Load Game** on the game-over screen, and on the single player screen when there is a save) open the original's save and load lists: each save with the level's picture, name and date. The save list has a **New Save** row first and asks "Overwrite?" before it writes over a save; a new save is a file `save_NNNN.ss2save` (no typing of a name). A save is also written as each level starts (not in a level of "Custom Level", which would take the campaign's place; a co-op host's own go to `coop_autosave.ss2save`) and, on a phone, whenever you leave the game for another app or the screen goes dark, and on a PC when you close the window (*Where you left off* in the list); **Continue** on the main menu loads whichever save was written last that can be read (not a co-op host's automatic saves, and not a save of the last level made before the campaign's end). **New Game** asks before it replaces an automatic save, and **Restart Level** on the game-over screen asks before it restarts. The player cannot save while dead or on the way out of a level. The files are our own (`quicksave.ss2save`, `autosave.ss2save`, `left_off.ss2save`, `custom_left_off.ss2save`, `save_NNNN.ss2save`, in `%APPDATA%\SS2RS\saves` on Windows); saves of the original are not read, and a build whose game state has changed refuses an older save. The save before the last one is kept beside each file as `.bak` and is loaded by itself when the file is damaged. See [Save files](SAVES.md).

## What you will notice

- Levels have their baked lightmaps (about 99 % of lit objects; the rest keep a flat light from the camera), their
  sky, distance haze and bloom, moving water, and shaped shadows of characters and props.
- In a haze the sky stays visible. The original draws the whole sky in the flat fog colour there; to get that, start
  with `--set sky_fog=on` (or set `sky_fog = true` in `settings.toml`).
- Collision uses each model's own collision mesh; the few models without one (about 10 of 2,000) collide with
  their coarsest drawn shape.
- Single-player levels start where the original starts them (the world's first chapter).
- A few world-embedded models with nothing to draw are left out (listed in the log).
