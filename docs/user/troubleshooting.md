# Troubleshooting

This page lists problems that can happen with what exists today. Items marked **planned** are not
built yet, so the fix is to wait for them. For the install steps, see
[Install and point SS2RS at your game data](install.md).

## Symptom, cause, fix

| Symptom | Cause | Fix |
|---|---|---|
| `no game folder: pass --data ... or set SS2_DATA_DIR` | `gro-tool` was started without a data folder. | Set `SS2_DATA_DIR` to the folder with the `.gro` files, or pass `--data <folder>`. |
| `no .gro archives in <folder>: point at the folder that contains All_PC_01.gro` | The folder has no `.gro` file directly inside it. This is usually the parent `Serious Sam 2` folder. | Point at the folder that directly contains `All_PC_01.gro`. |
| Tests print `SKIPPED (no game data)` and count as passed | `SS2_DATA_DIR` is not set, or it points at a folder without `.gro` files. | This is expected without game data. To run the data-gated tests, set `SS2_DATA_DIR` as in [install](install.md#pointing-ss2rs-at-the-data-without-the-first-run-screen). See [testing](../TESTING.md). |
| The engine reads without error, but some files are "not found" | A base archive (`All_PC_01` to `03`, `Movies_PC_01` or `02`) is missing. The game checks this at every start and names the missing file; `gro-tool` reads the archives that are there and does not check. | Put the missing archive back from your own copy. The game's first screen names it too when you choose the folder. |
| Behaviour differs from the original, with no error | A `Patch_02_*.gro` file is missing, renamed or from another copy. Patches replace base files, so the older copy is used. Who builds from source can ask `ss2-doctor` ([install](install.md)) for the patch level it finds; it cannot tell a renamed copy from the original. | Restore the original patch file names from your own copy (the list is in the [inventory](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/re/inventory.md)). |
| An archive fails to open, and the error names it | The archive is damaged or incomplete, for example a copy that stopped early or a file that was edited. One bad archive stops the whole mount. | Copy the archive again from your own install. Do not edit it. |
| A patch seems to have no effect | Patches are loaded in numeric order, and the newest copy of a file wins. The file was renamed, so the order changed. | Restore the original file name. |
| A `.gro` file you copied into the folder changes the game | Every `.gro` file directly inside the folder is loaded. | Remove files that are not part of the install from that folder. |
| A mod does not start | The main menu's SELECT MOD page lists the mods of your install; a mod that is damaged, misses another mod or needs program code of its own (InSamnity 2) is named there with the reason, and the game runs without it. | Read the reason on the SELECT MOD page. Mods with program code of their own are not supported. |
| Mac: "ss2-app" is not opened because Apple cannot check it | The packages are not signed with Apple. | Try to start it once. Then open System Settings, *Privacy & Security*, scroll down to *Security* and click **Open Anyway** (the button is there for about an hour), start it again and confirm. The steps are [Apple's](https://support.apple.com/guide/mac-help/mh40616/mac). |
| Error about a path that is too long on Windows (general advice, not checked against this project) | The install is in a deep folder, and Windows limits path length. | Move the install to a shorter path, for example directly under a drive folder. |
| The text window says "cannot start the renderer", or `no suitable GPU adapter` at start-up, a black window, or a crash when the window opens | The graphics driver or GPU is not usable by the renderer. The project does not yet publish a list of supported GPUs. | Update the graphics driver from the GPU vendor and try again. If it still fails, file a crash report with the GPU and driver version (see below). `ss2-app --gpu-report` lists what the program sees. |
| Wrong colours, flickering, missing things or a stop inside the graphics driver, with a new driver too | The driver has a fault with the graphics interface the game chose (Vulkan where there is one). | Try another one: in a command prompt in the game's folder type `set SS2_GPU_BACKEND=dx12` and then `ss2-app` (`vulkan`, `dx12` and `gl` can be chosen). `set SS2_GPU_POWER=low` takes the other graphics chip of a laptop. Say in your report which one worked. |
| The game is very slow and the log says the picture is drawn by the processor | No graphics driver is installed, so Windows draws with its software adapter. | Install the driver of your graphics card from its maker (NVIDIA, AMD or Intel). |
| Linker or compiler error when building from source on Windows | The C/C++ build tools are missing. | Install the Visual Studio Build Tools with "Desktop development with C++", as listed in [DEV_TOOLS.md](../DEV_TOOLS.md). |
| Linux: `version 'GLIBC_2.43' not found` | The package of 0.1.0 was built on a newer system than yours. | Take 0.1.1 or a newer [release](https://github.com/Ihor-Ihorevych/SS2RS/releases): they start on glibc 2.35 and newer. |
| Linux: "SS2RS needs the system library libxkbcommon-x11", or `Library libxkbcommon-x11.so could not be loaded` | Some of the lighter desktops do not have it. | Debian, Ubuntu, Mint: `sudo apt install libxkbcommon-x11-0`. Fedora: `sudo dnf install libxkbcommon-x11`. Arch: `sudo pacman -S libxkbcommon-x11`. |
| Android: the APK does not install | An SS2RS from before 2026-12-25, or one somebody built, is on the phone and has another signature; or Android is older than 8. | Remove the older SS2RS first; this deletes its saves, and the game files too if it had copied them into itself. |
| Android: there is not enough room for the copy | *Choose game folder* and a ZIP file put a copy of about 3 GB into the app, beside your own files. | Free some storage; what is copied already is kept. On Android 11 and newer the game also plays straight from your folder without a copy: put the unpacked files into the phone's storage, then tap *Allow access to all files*. |
| Android: the game does not find the folder | Up to 0.1.2 it must be named `SeriousSam2`, lie in the main storage next to `DCIM` and `Download` (not inside `Download`, not on an SD card), and hold the `.gro` files themselves. Newer versions find it under any name, up to three folders deep, on a memory card too; it must not lie in `DCIM` or `Android`. | Correct it, then tap *Look for the folder again*. *Choose game folder* is another way, and the only one on Android 10: it copies the files into the app's own storage and needs the space twice. |
| Android: the game closes by itself | It crashed, or the phone ran out of memory. | Open it again. Versions after 0.1.2 then offer to send a report: tap *Send report* and choose where it goes, for example our Telegram group [t.me/fd_rep](https://t.me/fd_rep). The same file lies in the phone's `Download/SS2RS` folder. With an older version tell us the phone's model, the level and what you were doing. Against too little memory: close other apps, and lower the texture size in the video options. |
| Android: the game closes at once, every time | Up to 0.1.2 it could not start on a phone without Vulkan, nor on a new one with memory pages of 16 KB. | Take a version after 0.1.2. If the graphics driver is what crashes, versions after 0.1.8 change to OpenGL by themselves after the second crash. |
| Android: the picture is black, wrong or very slow | Few phones have been tried; every graphics chip is a little different. | Play until you see it, go back to the main menu, tap *Telegram Group* and then *Send report* (after 0.1.2), and say what you see. Against a slow picture: lower the render scale and the texture size in the video options. |
| Android: "Allow access to all files" does not open the page with the switch | The phone did not accept the game's request. | Open the phone's settings, search for "all files access", choose Serious Sam 2 (SS2RS) and switch it on, then go back to the game. |
| The window opens with a placeholder menu or the first-run screen, and no campaign | The program has not found your game data. | Pick the folder in the first-run screen, or set `SS2_DATA_DIR` to the folder with the `.gro` files (see [install](install.md)). |
| Mac: the game's folder "cannot be read" although it is there | macOS asks before a program may look into Downloads, Documents, the desktop or another disk, and the answer was no. The Terminal is asked for, since the game runs in it. | System Settings, Privacy & Security, Files and Folders: allow the Terminal that folder, and start the game again. Or move the game's folder somewhere else, for example `~/Games`. |

## Where to see the log

The program writes a log file `ss2-app.log` and prints the same text in the terminal where you start it. On Windows the
file is `%LOCALAPPDATA%\SS2RS\logs\ss2-app.log`; on Linux `~/.local/state/SS2RS/logs/ss2-app.log`; on a Mac `~/Library/Application Support/SS2RS/logs/ss2-app.log` (in the Finder: Go, Go to Folder); in portable mode (`--portable`,
or an empty file `ss2-portable` next to the program) it is in `ss2-data/logs` next to the program. Set the `SS2_LOG` variable to
change the detail, for example `SS2_LOG=debug`. When the program cannot start or stops with an error, the text window beside the game says so and waits for Enter before it closes (`SS2_NO_PAUSE=1` turns the waiting off). On Linux, started without a terminal, it shows a message window instead. If the program panics it also writes a crash report, `crash-<number>.txt`, to
the `crashes` folder inside the log folder: attach it to your report (see the next section).

On Android the log lies in a folder that only the app can read. After a crash the game offers a report with the log in it the next
time it is opened, and *Telegram Group* in the main menu sends one at any time (after 0.1.2; see the table above).

## What to include in a report

Use the matching template in the
[issue templates folder](https://github.com/Ihor-Ihorevych/SS2RS/tree/main/.github/ISSUE_TEMPLATE):
crash, desync, visual parity, parity or bug. Each asks for:

1. the SS2RS version or commit, or the release tag;
2. your operating system and version;
3. your GPU and driver version;
4. whether `SS2_DATA_DIR` points to an unmodified retail install (yes, no or not sure);
5. the store, version and patch level of the game. The names of the `Patch_*` files in the folder are
   enough;
6. the steps to reproduce, what you expected and what happened;
7. the terminal log (with `SS2_LOG=debug`), and the panic message and backtrace if there is one
   (`RUST_BACKTRACE=1`);
8. for a desync, the log of every co-op peer from the same session.

Remove your user name and personal paths from the log before you post it.

**Do not attach or paste game files or game text.** That means `.gro`, `.wld`, `.tex`, `.mdl`,
`.exe`, `.dll` and other files from the game folder, and dialogue or menu text. The
[triage rules](../TRIAGE.md#8-game-content-in-reports) explain why. To identify your copy, you may
post the SHA-256 hash of a file you own, for example from `Get-FileHash -Algorithm SHA256` in
PowerShell or `sha256sum` on Linux and macOS.

A screenshot of the SS2RS window is fine if it shows only the bug and no copied game art. When in
doubt, describe the problem in words.

Security problems must not be reported as public issues. Use the private path in
[SECURITY.md](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/SECURITY.md).
