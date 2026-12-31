# Frequently asked questions

Answers come from the project's own documents. Where a feature is not built yet, the answer says so
and names the roadmap task.

## Legal and clean room

**Does SS2RS include Serious Sam 2?**
No. The repository and the release packages contain no game content: no `.gro` archives, `.dll` or
`.exe` files from the game, and no textures, models, sounds, movies or levels. See the
[NOTICE](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/NOTICE) file and the
[README](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/README.md).

**Do I need the game?**
Yes. SS2RS is designed to read the data of your own, legally obtained copy of Serious Sam 2. See
[Install and point SS2RS at your game data](install.md).

**Is SS2RS made by Croteam?**
No. It is an unofficial, independent project. It is not affiliated with, endorsed by or sponsored by
Croteam or Devolver Digital.

**How was the engine written?**
Under the [clean-room policy](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/CLEANROOM.md). How the game
behaves is learned from its files, from watching it and from studying its programs, a local decompile
included; the code is our own Rust. Nothing decompiled is copied, translated or published, and no code from
Serious Sam 1 is copied.

**Can I put game files in a mod or a bug report?**
No. The [modding policy](../MODDING_POLICY.md) forbids mods that contain game files. The
[bug triage rules](../TRIAGE.md#8-game-content-in-reports) forbid attaching them to reports.

## What works today

**Can I play Serious Sam 2 with SS2RS now?**
Yes. With your own copy of the game, the single-player campaign starts at the first level and runs
on: levels, enemies, bosses, weapons, pickups, secrets, scoring, lives, saving and loading, story
movies, music and sound, the HUD and the options screens. It is a beta: a few scripted moments may
be missing or not exact, and nobody has played the whole campaign to its end in one go yet. The
[README](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/README.md) lists what works and the known
rough spots. How to get it: [Install](install.md#in-short).

**What is done and what is next?**
The [roadmap](../roadmap/README.md) lists every task with its state (`[x]` done, `[~]` claimed,
`[ ]` open); its "Current focus" section says what matters now. The milestones are in
[section 5](../roadmap/README.md#5-milestones-and-exit-criteria); the code is ahead of the milestone
table (the campaign and co-op run), and what is still missing for 1.0 is mods with program code of
their own, finding games over the internet and polish. The project does not publish dates.

**Can I read the game's files with SS2RS?**
Yes, partly. `gro-tool` lists, searches and prints the files in the archives (`stats`, `find`,
`cat`, `list`). It is a developer tool that runs from a source checkout.

## Multiplayer and co-op

**Is there co-op?**
Yes, and it is young. One player hosts (a window of the game, `--host` or MULTIPLAYER in the menu) and
others join by address over plain UDP; the host decides everything and each client predicts its own
movement. A player can join a level that is already running. The netcode is written fresh rather than
copied from the original. How to start a game, ports and known gaps are in the
[co-op guide](../COOP.md); the design is in the
[design document](../superpowers/specs/2026-11-21-ss2rs-design.md). A server without a window or a
player of its own is `ss2-server` in the package ([how to run one](../DEDICATED_SERVER.md)); in 0.1.0 it is
`ss2-app --dedicated`, because the `ss2-server` of that release does nothing yet. Not built:
finding games over the internet (no relay or NAT traversal; use a forwarded port, a VPN or a rented
server) and encryption.

**Will it be cross-platform?**
It is. Every release has packages for Windows, Linux and macOS, and an experimental APK for Android
with touch controls and gamepad support, which has been tried on one phone only
([how to install it](install.md#in-short)). A phone and PCs can play co-op together, when all have the
same version.

## Mods

**Can I use mods?**
Yes, data-only mods such as Sam 2 Renovation. Choose them on the SELECT MOD page of the main menu (the choice takes effect when you leave the page) or start the game with `--mod sam2renovation` (`--mod none` is the plain game). A mod that cannot be started
is named on screen and the game runs without it. A save remembers the mods it was made with, and the game says so when it is loaded
with other ones; players in a co-op game need the same mods. If a mod you chose is no longer there, the others still start and the game names the one that is missing.
On a phone, put the mod in the game's folder, then choose the game folder again in the menu: the game copies mods that need no program code of their own along with its files. The mod format is documented in [docs/re/mods.md](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/re/mods.md):
a mod has a `.mod` descriptor and `.nfo` file, and overlay `.gro` archives that replace or add files.
How mods are mounted is in `docs/MOD_LOADING.md`.

**Can InSamnity! 2 work?**
No. The game recognises it and says why it does not start it. That mod ships its own replacement
game module (a `.dll`), and the [modding policy](../MODDING_POLICY.md) notes that a Rust engine cannot
load it. How such mods are handled is a planned decision (the spike T13-002).

**What may a mod contain?**
Read the [modding policy](../MODDING_POLICY.md), especially sections 2 to 4. In short, a mod may
contain its author's own content and may refer to the player's files by path, but it may not contain
game files or copies of them.

## Data and privacy

**Does SS2RS collect data about me?**
No. There is no telemetry in it. The game contacts the internet by itself for one thing: at its start
it asks GitHub which release is the newest. GitHub sees your internet address, as any web page does, and
the version of SS2RS you have; nothing else is sent. To switch it off: Options, Network, "Look for new versions".

**Does SS2RS need an internet connection?**
No: the game and the campaign run offline. Co-op needs a network between the players (a LAN, a VPN or
a forwarded UDP port); there is no relay or internet server list yet.

## Bugs and support

**Where can I ask something?**
In the Telegram group [t.me/fd_rep](https://t.me/fd_rep); the game's main menu leads there too.

**How do I report a bug?**
Open an issue on
[GitHub](https://github.com/Ihor-Ihorevych/SS2RS/issues) with the template that matches the problem:
crash, desync (for co-op peers), visual or gameplay parity, or a general bug. The steps and the
fields are in [Troubleshooting: what to include in a report](troubleshooting.md#what-to-include-in-a-report).
Security problems must not be reported in public; see
[SECURITY.md](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/SECURITY.md).

**Will someone answer my report?**
The triage targets are volunteer goals: a first response within 7 days, and an acknowledgement of
critical (S1) reports within 3 days. They are not guarantees. See [TRIAGE.md](../TRIAGE.md#6-response-goals).

## Contributing

**How can I help?**
Read [CONTRIBUTING.md](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/CONTRIBUTING.md).
Work is taken from the roadmap by claiming a task first. Testing and bug reports help too; see the
[testing strategy](../TESTING.md) for what the automated tests cover.

**Can I write a mod?**
Yes, a data mod in the original's own format: SS2RS loads those (see [Mods](#mods)), and
[Mod validation](../MOD_VALIDATION.md) describes a checker for them. [Start here](../modding/start-here.md) leads
through the guides for modders, with a tutorial. A mod with program code of its own cannot be written yet (T13-005).
