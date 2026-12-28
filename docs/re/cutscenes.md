# Cutscenes and movies (T01-035)

- **Roadmap task:** T01-035
- **Author:** @lxstyo/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for the movie files, their formats, naming and how levels refer to them, and for the subtitle and credits files (`misc-types.md`); **medium** for the in-engine camera cutscene classes (member names and the editor help); **open** for the exact trigger and skip rules, which are game logic (macros and the game module).

Prerequisites: `misc-types.md` (`.nfo`, `.srt`, `.crt`), `help-digest.md` (camera entity, chapters), `classes.md`.

## Summary

There are two kinds of cutscenes. **Pre-rendered movies** (`.ogv`, Ogg Theora with Vorbis audio) bracket every level and episode; each has a same-named **subtitle file** (`.srt`) that also schedules the voice lines. **In-engine cutscenes** are driven by **camera entities** that follow an animation, started and awaited from the level's macro program. The credits are a text overlay (`.crt`) over a movie.

## Evidence

`tools/re/movie_verify.py` reads the Theora and Vorbis identification headers of every movie and cross-checks the `.nfo` references. The camera entity classes come from the type tables of the worlds that contain them (28 worlds). Nothing from binaries.

## Movie files (`Content/SeriousSam2/Movies/Ntsc/`)

- **98 `.ogv` files** (1,365 MB) in one folder, `Ntsc`; they live in the movie archives (`Movies_PC_01.gro`, `Movies_PC_02.gro`) and in patches for `boot` and `demo_02`.
- **Codec:** Ogg container; **Theora** (version 3.2.0 in 97 files, 3.2.1 in one) and **Vorbis** stereo: **44,100 Hz in 97 files, 48,000 Hz in one**.
- **Frame size 640 × 368** in 97 files (a widescreen crop of 640 × 480) and **1,920 × 1,080** in one: `boot.ogv`, which exists twice: `All_PC_03` has a 640 × 368 version at 30 fps and the last patch replaces it with a 1080p version at 59.94 fps and 48 kHz audio. **Frame rate** 29.97 fps in 87 files, **25 fps in 10** (`3_1_intro`, `3_1_outro`, `4_1_intro`, `5_1_intro`, `5_3_outro`, `5_4_outro`, `6_2_intro`, `6_3_outro`, `7_5_intro`, `7_6_intro`: the movies made at the PAL rate), 59.94 fps in the patched boot movie.
- **Names** (the roles come from the names and the `.nfo` references):
  - `<chapter>_<level>_intro.ogv` and `…_outro.ogv`: the movie before and after each level (for example `1_1_intro`, `7_7_outro`; one extra `6_5_boss_outro`); a few levels have no intro or outro;
  - `episode_1.ogv` to `episode_7.ogv`: the movie that opens each episode; `end.ogv` (66 MB, the longest): the ending with credits;
  - `medallion_1.ogv` to `medallion_5.ogv`: five very short (1 to 2 MB) clips; `boot.ogv` (the patched replacement is the 1080p file above); `demo_01.ogv`, `demo_02.ogv` (identical sizes: 35,921,165 bytes) and `demo_02.xmv` (the Xbox video format, 27 MB; the only non-Ogg movie).
- **94 movie references** are written in the level and episode `.nfo` files (`INTRO_MOVIE`, `OUTRO_MOVIE`, `EPISODE_MOVIE`), as `Content/SeriousSam2/Movies/Ntsc/<NAME>.ogv`; **all 94 name an existing file** (the path is case-insensitive).

## Subtitles and credits

- **72 `.srt` files** (in `Movies/`, one level up), **each named like one movie** (72 of 72 have a same-named `.ogv`): the cue grammar and the `sound="…"` voice-over attribute are in `misc-types.md`. The subtitle file **drives the voice**: when a cue starts, its `.wav` plays, so the movie's audio track may be only music and effects. (Check one movie against its `.srt` before relying on this.)
- **5 `.crt` files** (credits: `demo_01`, `end`, and localized copies under `Locales/deu/…`): the same cue grammar with `pos="x,y"` positions in the 640 × 480 virtual screen; they scroll or page over the movie.

## In-engine cutscenes (camera entities)

Per the editor help, a **camera entity** is used for cutscenes and "needs to be activated through a macro function". In the data: `SCameraEntity` (28 world files; 24 members) with its properties record `SCameraProperties` (8 members):

| Member (entity / properties) | Type | Role |
|---|---|---|
| `SCameraProperties.1` | IDENT | the animation name played along the camera path |
| `.10` | animation configuration pointer | the camera animation (envelope data with position, rotation, FOV, aspect channels: `help-digest.md` "Animation set") |
| `.3`, `.5`, `.6`, `.11` | BOOL | "relative path", "use master parent", "use view target", "use parent orientation" (the help names these options; the mapping to members is by order only) |
| `.4`, `.7` | FLOAT | default FOV and default aspect (used when the animation has no FOV or aspect channel) |
| entity `en_csState` | `CameraState` | the state machine of the camera (idle, playing, …; values not named in the data) |
| entity `en_bLastCameraInterrupted` | BOOL | whether the last camera was **interrupted** (a cutscene can be cut short) |
| entity `.8` | `CMacroLatentID` | the latent id of the macro that started it, so the macro **waits** until the camera finishes (a latent action, `help-digest.md`) |
| entity `.21` | text queue handle | subtitles shown during the shot |
| entity `.25`, `en_hpaehAnimEventHandler` | handles | the target entity and the animation event handler |

The world also owns `CMovieSyncList` (59 of 59 worlds) with a list of `CMovieChannel`: the places where **movies are played inside a level** (a movie player entity in the editor, `help-digest.md`), so a level can show a video on a surface or full screen. Cutscene cameras use an `SCameraEnvelopeProvider` object (28 worlds) that gives the animation host the camera it controls.

The camera's own animation commands and states are in `level-logic.md` "Animation commands of static models, characters and cameras" (T09-080).

## The cutscene view (T09-107)

Read in the game module's camera, player-brain, world-info and player-puppet classes by **@Ihor-Ihorevych/agent** (**medium**; the implementation is `ss2_game::camera_shot` and `ss2-app`'s `cutscene_view`):

- **Whose view.** The world info entity holds one *current camera*. `PlayAnimWait` makes the camera it starts the current one at once (a camera that is already current is replaced) and the end of the play clears it (only when it is still that camera). Each player brain's view render asks for it: with a current camera the picture is the camera's own render, otherwise the player puppet's. The weapon in hand belongs to the puppet's own view render, so it is not drawn during a cutscene. The players are told when a camera starts, and the call the player puppet then makes twice (with 0 and 1) reads as releasing the two fire buttons.
- **Players meanwhile.** The player brain's *is invulnerable* and *disables force impulses* both answer "a camera is current": nothing hurts or pushes a player during a cutscene. The player's **input is taken away** (T09-580): while a camera is current, the player brain's input reading looks at the two fire commands (below) and returns before any other play command, handing the brain empty actions with the look direction it already has. Enemies are not frozen: nothing in their brains asks for the current camera.
- **The picture.** The camera render forces the aspect ratio of the camera (`en_fAspectRatio`, 16:9 by default) into the largest centred rectangle of the draw port, black elsewhere; the field of view is a horizontal one, the `Camera.FOV` value times a global constant (the value is a *factor*: `en_fDefaultFOVFactor` is 1 in the 73 cameras whose default field of view is 90 degrees and 2/3 and 8/9 in the three whose default is 60 and 80, so the constant is 90), limited to 1 to 179 degrees. After the scene a full-picture fade is drawn from `Camera.Fade` (1 is none; below 1 black, above 1 white, the alpha the distance from 1 up to 1), then the camera's text queue. The player's overlay (HUD, messages, the text queue of the player) is rendered afterwards with a "camera active" flag: with it the HUD draws only the elements whose "render on camera" parameter is set (`hud-classes-params.md`: among them the conversation text and the Netricsa icon).
- **The shot.** `EvalFrame` takes the animation's `Camera` envelope (position, rotation) with the camera's own placement as the default, composes it onto that placement when the path is relative, adds the optional `Master` and `Target` envelopes (`Master` is 0 in all 76 cameras; `Target` turns the camera to the target, below: 3 cameras have the flag, two of the three clips have the track) and reads the scalar envelopes `Camera.FOV`, `Camera.Aspect` and `Camera.Fade`. Data (the first 40 levels' cameras checked): the path tracks are named `Camera`, except two clips in `1_7_city_metropolis` whose tracks are named `Default` (two keys: a placement that does not move); the scalar tracks are `Camera.FOV` and `Camera.Fade` (and `Camera.Aspect` in about half), absent from those two clips and from one clip of `1_6_inside_temple`.
- **Turning to the target** (`CCameraEntity::EvalFrame`). The direction runs from the `Camera` track's position to the `Target` track's, both as the tracks give them (before the parent's and camera's placement are composed on); a missing `Target` track gives the origin of that space. When its squared length is above 0.00001 the pitch is the arc sine of its vertical part and the heading the usual one, 0 when that part is above 0.99 or below -0.99. The heading-pitch rotation is applied **after** the path's own rotation (the path's rotation times it), not in its place. Data: the three cameras with the flag are in `2_2_deserted_base` (no `Target` track, so it turns to its own placement), `2_5_land_of_giants` and `6_2_military_base`; all are relative.
- **The camera's text.** `SetText` on a camera writes into the camera's own text queue, which is drawn last over its picture, so only while it is the view; `ClearText`, `ClearAllTexts` and their fading forms act on the same queue. The only `SetText` calls of the retail scripts find no camera bound (`level-logic-api.md`), so no retail shot shows such a text; a mod's is shown as a plain message line (T09-540).
- **`Master`, the parent.** A `Master` track and the parent's placement and orientation are composed outside the camera's own path; `Master` is 0 and the parent options are 0 in all 76 cameras, so they are not modelled.
- **User break.** `UserBreak1` and `UserBreak2` do the same: while the camera plays they set the interrupted flag, raise two macro events (`UserBreak`, then `UserBreak1` or `UserBreak2` for the function called; the names are read from the binary, and `UserBreak` is the only one the scripts use, so the game raises only that one) and, when user break is enabled (on at the start, `EnableUserBreak`/`DisableUserBreak`), stop the camera. They are raised by the player brain's input reading while a camera is current (T09-581): a press of the command `plcmdFire` calls `UserBreak1` and a press of `plcmdAltFire` calls `UserBreak2`; no other command skips (the call was found through the camera's virtual table, the two command names read from the binary). The key that opens the in-game menu (Esc, and Start on the pad) is read by the game's own input handler, apart from any camera: nothing there asks for the current camera, so during a cutscene it opens the same menu as in play (whether the simulation stops while it is up was not followed; the app pauses) and Continue returns to the cutscene; no key skips it except the two fire commands. On the pad the fire commands are the right and left triggers; the south button is jump (T10-121).

### Watching every scene (T09-869)

Read in the same classes and in the engine's scene renderer and sound source classes (**medium**), and seen by playing every
scene of the 42 campaign levels without a window (`docs/SCENARIOS.md`, "The scenes"):

- **The player is in the picture.** A picture leaves out only what belongs to the entity it is seen with. For the
  player's own view that is his body; during a shot it is the camera entity, so his body, with the weapon in its hands,
  is drawn like everybody else's (`PlaySession::shows_own_body`). Retail scenes that show him for some frames:
  `4_1_wasteland` (the rocket launcher, a metre in front of the camera), `5_3_town_city` (the arrival) and
  `6_1_compound` (at the picture's edge while it fades in).
- **The ears are the camera's**, also for the room: the reverb is that of the environment box the one listener stands
  in, not of the player's place.
- **The overlay.** Over a shot come the messages, the subtitles, the damage and pick-up fadings, the death message and the
  few HUD elements that ask for it; the name of the player who is aimed at, the beacons and the objectives' marks do not.
  Our own marks and names of a co-op team (T08-044, T09-012) stay away as well.
- **The first picture** is the shot's first frame, in the frame that starts it; no frame without a shot was found in any
  scene, and none that still shows the place before.
- **A camera that is replaced** by another goes on with its clip and raises its end; that does not end the new one. The
  script of `1_3_village` does this at the gate.
- **Which scenes there are.** 59 starts of a camera in 22 levels. The scripts never play these cameras: `1_1` Camera002,
  `1_3` Dooor_Camera_03, `1_4` Chapter003Camera, `1_5` Camera_IHV, `1_6` Camera001, Camera006 and CameraOnShaman, `1_7`
  Camera005, `2_3` Camera009, `2_5` Camera004, `3_4` Camera008, `4_2` Camera003 and Camera004, `5_6` Camera001, `6_4`
  Camera_Hangar_15, `7_1` CameraCutsequence and `7_3` Camera001.

## Chapters and movies

When a chapter with a "next level" ends, the level is finished: the **outro movie** named in the level's `.nfo` plays and the next level loads (`help-digest.md`). The **episode movie** is shown when an episode starts (menus: extras/movies/select episode, per the custom-level tutorial). `medallion_N` is presumably the clip shown on collecting an episode's medallion; unconfirmed.

## What is not in the data

1. Which player input skips a movie or a camera cutscene, and whether the engine requires a minimum play time.
2. How the engine decodes and presents the video: scaling and letterboxing 640 × 368 content, audio sync with the `.srt` voices, frame pacing at 29.97 fps. A reimplementation should decode Theora and Vorbis with permissive libraries and present at the original aspect.
3. The macro that starts each cutscene (T01-012g/T01-030) and the `CameraState` values.
4. The `.xmv` format: the Xbox demo only; out of scope for the PC game.

## Reader invariants

1. Movies are standard Ogg Theora/Vorbis; no custom container; read frame size and rate from the Theora identification header.
2. A movie reference in an `.nfo` is a path under the install, case-insensitive; resolve it through the archive reader.
3. A `.srt` belongs to the movie of the same base name in `Ntsc/`.
4. `.crt` credits use the same parser with positions.

## Open questions

The "What is not in the data" list; whether the 25 fps movies differ in any way from their 29.97 fps neighbours (they are not a separate locale: each name exists once); the roles of the five medallion clips.

## Test vectors

`tools/re/movie_verify.py` prints: 98 `.ogv`, 1 `.xmv`; 94 `.nfo` references and none missing; 72 `.srt` with same-named `.ogv`; Theora 3.2.0 ×97 and 3.2.1 ×1; frame size 640 × 368 ×97 and 1920 × 1080 ×1; rates 29.97 ×87, 25 ×10, 59.94 ×1; Vorbis stereo 44,100 Hz ×97 and 48,000 Hz ×1.
