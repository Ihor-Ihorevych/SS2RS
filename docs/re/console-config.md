# Console variables and commands, start-up scripts, profiles, key binds (T01-033)

- **Roadmap task:** T01-033
- **Author:** @lxstyo/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for the start-up files, the script syntax and the variable names (read from the shipped scripts and from the modules' name tables); **medium** for which names are user-settable console variables and for the services and commands (names and types are certain; behavior is inferred from names, the help file and the scripts); **low** for the file formats of the profile and the key-binding table (neither is in the install); **open** for the default key assignments and the meaning of most numbers.

Prerequisites: `misc-types.md` (`.cfg` files), `mods.md` (`DefaultMod.txt`), `player-rules.md`, `menus-tables.md`, `gui.md` (menu screens), `localization.md` (string keys). The generated name list is **`console-variables.md`**.

## Summary

The engine has a **console**: a registry of named global variables and callable functions, a small **script language** to set them, and **start-up scripts** (`*.cfg`) that run in a fixed set of module sections. The game keeps **per-player profile settings** (sensitivity, invert look, controller presets, key assignments) in a profile folder created at run time. The install ships only four tiny scripts, one safe-mode settings file and no profile data, so **the default key bindings are not in the data** (they are in code, see "Key bindings"): this spec gives what is known (the vocabulary, the option lists, the files and the names) and lists what a reimplementation must decide itself (T03 input, T09 menus).

## Evidence

- The five `Config/` scripts and `DefaultMod.txt`, read in full (sizes below).
- **Names** from the modules: the decorated C++ names that `Core.dll`, `Engine.dll`, `ProcRender.dll`, `Shaders.dll`, `Sam2Game.dll`, the graphics and sound back-ends export (a global variable's decorated name carries its type: float, int, long, unsigned long, bool), and plain name strings inside four of them. **Names and types only**: no code, no values other than those of the shipped scripts (`conventions.md` §5).
- File names the executables refer to (strings of `Sam2.exe`, `DedicatedServer.exe`, `Core.dll`, `Sam2Game.dll`).
- The editor help (`help-digest.md`) for the console line of the editor and the profiler variables.
- The menu layouts' text keys (`localization.md`) for the profile options.

Nothing was run; no values were read from process memory.

## Start-up files

| File | Where | Size | Role |
|---|---|---|---|
| `autoexec.cfg` | `Content/SeriousSam2/Config/` (in `Patch_02_068.gro`) | 192 bytes | start-up script of the PC game: starts the two **local remote-console services** (below) |
| `autoexec_xbox.cfg` | same | 915 | the console build's script: stealth mode, FPS and memory display, a small remote-console buffer, a file-based remote console, lower crumb density (distance bias 0.8, density bias 0.6), **4 player profiles** and a vertical look sensitivity of **0.75** |
| `user.cfg` | same, **loose** in the install | 35 | one assignment: an empty remote-console **administrator password** (`rcts_strAdminPassword`); the place for user-written settings |
| `SafeMode.cfg` | same, **loose** in the install | 2,974 | **112 variable assignments** (`[Engine]` 72, `[Sam2Game]` 29, `[ProcRender]` 6, `[Shaders]` 5): a minimal-quality, windowed, 1024 × 768 profile for recovering from a bad video setting |
| `boot.cfg` | same | _absent_ | named in the Xbox script ("if changing of stealth mode isn't locked by `boot.cfg`") and in both executables: an optional script that runs **before** the others; it does not ship |
| `Sam2.ini`, `DedicatedServer.ini`, `Content/<Mod>/<Mod>.ini` | `Content/SeriousSam2/`, `Content/%1/` | _absent_ | the executables look for an `.ini` for the game (client), for the dedicated server and for the selected mod (`%1` is the mod name); none ships |
| `DefaultMod.txt` | `Content/` (in `Patch_02_068.gro`) | 313 | names the **default mod** (below) |
| `CurrentMod.txt` | `Content/` | _absent_ | the user's mod selection; `Core.dll` contains a format string of the form `CURRENTMOD = <name> ;`, so it presumably writes the file |

**Order** (T01-081, read in `Sam2.exe` and `Engine.dll`: `vmProcessConfigFile`, `vmLoadCvars`, `vmProcessCmdArgs`, `vmExecuteBatchedCommands`, `vmSaveCvars`; high): `Config/boot.cfg`, `Config/autoexec.cfg`, `Config/user.cfg` (all under `Content/SeriousSam2/`, a missing file is only logged); then the saved variables from `Content/SeriousSam2/Sam2.ini`, or `Content/<mod>/<mod>.ini` when another mod is selected; then the command line, where `+name value` pairs set variables. A later value wins. On exit the engine rewrites the `.ini` with every persistent variable of every loaded module (not in stealth mode). `SafeMode.cfg` is **not** run in a normal start.

Statements for a module that is not loaded yet wait in a queue and run when it loads. **An assignment to a name no variable has does nothing, without a message** (the engine looks the name up, then its editor name); a dotted name addresses a member of a structure.

### `DefaultMod.txt` (and a correction to `mods.md`)

A text file: `#` comment lines saying that the file names the default mod, that it is read both by the build system (to find dependencies) and by the program when loading the selected mod, and that **to switch to another mod you save a copy as `CurrentMod.txt` and change `CURRENTMOD`**; then the single statement `CURRENTMOD = SeriousSam2.mod ;`. So **the mod selection is a one-line config file with the same `NAME = value ;` grammar as `.mod` and `.nfo`**, read from `Content/CurrentMod.txt` if it exists and otherwise from `Content/DefaultMod.txt`. (An earlier version of `mods.md` said the file does not ship; it ships inside `Patch_02_068.gro`. `mods.md` is corrected in the same change.)

## The script language

The scripts use one small language (shared with the `.mod`/`.nfo` family for plain assignments):

```
[Module]                      // a section: the module whose variables follow (Core, Engine, ProcRender, Shaders, Sam2Game)
name = value;                 // numbers (0.25, 1024, 0.8f), quoted strings ("SMainMenu"), no suffix needed on floats
if(!dbg_bLockStealthMode) { dbg_bStealthMode = 1; } else { … }   // C-like conditions on variables
svcStartService(ident("Service.RConServer_Local"));              // a call; ident("…") makes an identifier from a name
// comment to end of line
```

- **Sections** name the module that **owns** the variable (they decide when it is applied: a module's variables exist once the module is loaded, which is why the PC script has only `[Engine]`). Variable families seen per section: `[Core]` `dbg_`; `[Engine]` `gfx_ d3d_ ogl_ tex_ lmp_ mdl_ ren_ sfx_ dsd_ snd_ prf_ rcon_ rcts_`; `[Shaders]` `sha_`; `[ProcRender]` `efx_ crm_`; `[Sam2Game]` `con_ sam_ hud_ men_ plp_ inp_`.
- **Values**: integers, floats (with an optional `f` suffix: `0.8f`), strings in double quotes; booleans are 0 and 1.
- **Statements** end with `;`; blocks use braces; `if (…) … else …` exists; `!` negates. No other statement kinds occur in the shipped scripts.
- **Hungarian type tags** in the names (`b` boolean, `i` integer, `f` float, `str` string, `sl`/`ul` signed/unsigned long, `pix` pixel count, `ct` count, `tm` seconds) say how to parse the value; the decorated export names confirm them (bool/int → `int`, `f` → `float`, `sl` → `long`, `ul` → `unsigned long`).

## Console variables

`console-variables.md` lists **450 names in 40 families** (name, type, the modules it appears in, and the safe-mode value when `SafeMode.cfg` sets it). Counts per family: `gfx` 63, `sam` 51, `net` 46, `phy` 32, `sha` 25, `ren` 21, `hud` 16, `md` 16, `men` 16, `sfx` 15, `d3d` 11, `crm` 10, `dbg` 10, `prf` 10, `tex` 9, `inp` 8, `efx` 7, `sim` 7 and 22 smaller families. What the families are for:

| Family | What it controls (from the names and the scripts) |
|---|---|
| `gfx_ d3d_ ogl_` | window and full-screen mode, resolution (`gfx_pixResWidth/Height`), refresh rate, VSync (`gfx_iWaitVSyncs`), anti-aliasing, HDR, FPS caps for the active and the inactive window (`gfx_iMaxFPSActive` 10,000 and `gfx_iMaxFPSInactive` 20 in safe mode), gamma, brightness, contrast, per-channel bias, occlusion-query count, pixel-program version limits, which graphics API (`gfx_iAPI`, 2 in safe mode) |
| `tex_ lmp_ mdl_ ren_` | texture and light-map quality, filtering, anisotropy, LOD bias, maximum size and base mip; model weights per vertex (safe mode **2**), hardware skinning, animation cache (**64** cached models); occlusion culling, visibility groups, LOD bias, near clip plane (**0.1**), dynamic shadow quality and size (**128** pixels) |
| `sfx_ dsd_ snd_` | sound back-end, EAX, active sounds (**20**), same sound at once (**5**), streaming packets (**8** of **8**), master volume, attenuation by voice (**0.75**), effects/music/movie volume |
| `sha_ efx_ crm_` | shader options (offset mapping, refractions, cube reflections), particle and bloom bias, lens-flare quality (**3**), "crumbs" (small ground decoration) density, distance and caching |
| `con_ ccn_` | the in-game console and chat console: lines shown (**10**), height ratio (**0.25**), line life (**5 s**) and fade (**2 s**) |
| `hud_ men_` | what the HUD shows (crosshair, weapon, info, coordinates, ping, bandwidth, time, copyright, logo), menu safe zone, attract mode, menu music volume |
| `sam_` | game options: movies skipped, boot sequence, debris on/off and **maximum debris (20)**, ragdoll deaths, subtitles and voices for Sam, Netricsa and NPCs, server name, map list and map directory, start-as-server, connect string, level to start, demo file and loop, cheat level (`sam_iEnableCheats`), voting (duration, percentage), disabled items and vote types |
| `net_ cli_ ser_ rcts_ rcon_` | networking: ports, passwords (connect, observer, VIP, admin), maximum clients and observers, bandwidth limits (`cli_iMaxBPS`, `cli_iMaxOutBPS`, low/high-quality BPS), timeouts, packet-loss and latency emulation, update time limits, compression, ban list (`ser_strBanList`), Steam game server and VAC flags, the remote-console administrator password and welcome note |
| `phy_` | the physics solver: iterations, sub-step size, sleeping thresholds, warm starting, friction and bounce switches, thread count (`physics.md`) |
| `prf_ dbg_ mmp_ mmt_ fil_ thr_ md_ str_` | profiler and FPS display (`prf_bShowProfiler`, `prf_bShowFPS`, `prf_strOutputFilter`, `prf_tmRefreshInterval`), debug and stealth modes (`dbg_bStealthMode` = no log or report files), memory tracking, file system (`fil_bPreferZips`, write-cache size), worker threads (`thr_iMaxWorkerThreads`), data-type system switches (`md_bAllowRawLoading`, `md_bSaveTextFiles`: how resources are read and written), locale (`str_strCurrentLocale`, `str_strLocaleDir`, `str_strTransPrefix`: `localization.md`) |
| `plp_ inp_` | player profiles (`plp_iMaxPlayerProfiles`, `plp_strActiveProfile`, `plp_bClearAchievementProgress`) and input (`inp_fMouseSensitivity`, `inp_fYLookSensitivity`, `inp_bInvertMouseY`, `inp_bMouseSmoothing`, `inp_iControllerDeadzone`, `inp_bGamepadChecks`) |
| `sim_` | the simulation time factor (`sim_fRealTimeFactor`) and similar |

Two details matter for a reimplementation:

- **Named settings exist for the user's graphics and sound choices**; a reimplementation's settings schema (T03-014) can reuse the *names and meaning* of the useful ones, but need not copy the whole list (about half the 450 names are debugging switches).
- `SafeMode.cfg` documents the **minimum-quality values of the 112 most important settings**: a ready list of what a "safe mode" must reset (windowed 1024 × 768 at 4:3 with `gfx_fAspectRatio` 1.3333, no anti-aliasing, no HDR, no refractions, anisotropy 1, texture and light-map quality 0, 20 active sounds, no ragdolls, subtitles and voices on).
- One safe-mode name, **`sha_bAllowOffsetMapping`**, appears in **no** module, while `Shaders.dll` and `Sam2Game.dll` contain `sha_bNoOffsetMapping` (the opposite sense): the script is stale for that setting (unknown names are presumably ignored or reported; the data does not say which).

### Initial values in the modules (T01-081, medium)

The variables that `Engine.dll` and `Sam2Game.dll` **export** have their initial value read from the module image. A start-up script, the profile or the module's own start-up code may change it afterwards, so this is the value before any of that. Booleans are 0 or 1. The names below drop the family prefix of the first column.

| Family | Name and initial value |
|---|---|
| `bkr_` | `fLowLightMapCoverageReportThreshold` 0.2, `iMaxOcclusionMapSize` 2048 |
| `bmk_` | `bOnScreenReport` 1 |
| `ccn_` | `fChatFontScale` 1, `fHeightRatio` 0.333, `fLineFadeTime` 2, `fLineLifeTime` 5, `iLastLines` 5 |
| `cld_` | `bUseCollisionGrid` 1, `bUseCollisionMeshTree` 1 |
| `cli_` | `iBPSQualityTreshold` 110000, `iHighQualityBPS` 100000, `iLowQualityBPS` 12000, `iMaxBPS` 100000, `iMaxOutBPS` 7500 |
| `con_` | `fHeightRatio` 0.333, `fLineFadeTime` 2, `fLineLifeTime` 5, `iLastLines` 0 |
| `dbg_` | `bAtHome` 1, `bDumpStackOnError` 1 |
| `dsd_` | `bAllowEmulation` 1 |
| `efx_` | `bFog` 1, `iLensFlareQuality` 3 |
| `gfx_` | `bDisableMultiMonSupport` 1, `bRenderParticles` 1, `ctAntiAliasingSamples` 1, `ctMaxOcclusionQueries` 1024, `fBlueBias` 1, `fContrast` 1, `fGamma` 1, `fGreenBias` 1, `fMaxLineWidth` 1, `fMaxPointSize` 1, `fRedBias` 1, `fSubPixelPrecision` 1, `iAPI` 2, `iCurrentAdapter` -1, `iFrameNumber` 1, `iLevels` 256, `iMaxFPSActive` 10000, `iMaxFPSInactive` 20, `iMaxTextureAnisotropy` 1, `pixResHeight` 720, `pixResWidth` 1280, `pixWinHeight` 720, `pixWinWidth` 1280 |
| `inp_` | `bMouseSmoothing` 1, `fMouseSensitivity` 1, `iControllerDeadzone` 12000 |
| `lmp_` | `iMaxSize` 11, `iRenderingMode` -1 |
| `mdl_` | `bCacheAnimations` 1, `bHardwareSkinning` 1, `ctMaxCachedModels` 64, `iMaxWeightsPerVertex` 2 |
| `msh_` | `iEnableCollisionMeshOnAllModels` -1 |
| `net_` | `bUseVAC` 1, `iPort` 27015 |
| `onl_` | `bCheckForUpdates` 1, `fVoiceThroughSpeakersVolume` 0.9 |
| `phy_` | `bAdaptiveIterations` 1, `bBouncing` 1, `bContactReduction` 1, `bDepthCorrection` 1, `bFrictionIndex` 1, `bFrictionRandomized` 1, `bSleeping` 1, `bTunnelingProtection` 1, `bWarmStarting` 1, `fAngularVelocityThreshold` 0.0316228, `fGlobalSp` 0.2, `fLimitSp` 0.2, `fLinearVelocityThreshold` 0.0316228, `fQuickSleepAngularVelocityThreshold` 0.707107, `fQuickSleepLinearVelocityThreshold` 0.1, `fSORFactor` 1, `fSleepDelta` 0.5, `fSleepThresholdBaseFPS` 90, `fSolutionThreshold` 0.1, `fSubstepSize` 0.01, `fWarmStartFactor` 0.9, `iAccIterations` 10, `iContactClusters` 3, `iEquationOrder` 2, `iMaxThreads` 2, `iSolverSubsteps` 10 |
| `plp_` | `iMaxPlayerProfiles` 64 |
| `ray_` | `fHitDistance` 3e38, `fMaxDistance` 3e38 |
| `rcon_` | `slMaxBufferSize` 131072 |
| `ren_` | `bFrustumCulling` 1, `bOcclusionCulling` 1, `bVisibilityGroups` 1, `ctOcclusionPassThreshold` 8, `fCullBiasSizeTreshold` 10, `fDynamicShadowCullSize` 0.02, `fDynamicShadowFadeSize` 0.1, `fDynamicShadowSlanting` 0.75, `fLODBias` 1, `fNearClipPlaneDistance` 0.1, `fOcclusionSizeTreshold` 0.25, `iDynamicShadowQuality` 3, `pixDynamicShadowSize` 256 |
| `sam_` | `ctAmmoTypes` 12, `ctFavoriteWeapons` 10, `ctPowerUpTypes` 10, `ctWeapons` 17, `fEndOfRoundDelay` 10 |
| `scc_` | `bSaveBinary` 1 |
| `ser_` | `bAllowSend` 1 |
| `sfx_` | `bAllowEAX` 1, `ctStreamingPackets` 8, `fAttenuationByVoice` 0.8, `fMasterVolume` 1, `iAPI` 2, `iCurrentAdapter` -1, `iMaxActiveSameSounds` 5, `iMaxActiveSounds` 25, `iStreamingPacketSize` 8 |
| `shd_` | `fClipOffset` 0.1 |
| `sim_` | `bCheckWorldVersion` 1, `fRealTimeFactor` 1, `fStepMax` 0.1, `fStepMin` 0.001 |
| `snd_` | `fEffectsVolume` 0.85, `fMovieVolume` 0.9, `fMusicVolume` 0.8 |
| `tex_` | `fLowCoverageThreshold` 0.2, `iAnisotropy` 1, `iFiltering` 22, `iMaxSize` 11 |

Exported and **zero in the image** (zero, or set at start-up): `bmk_bAutoQuit`, `bmk_bBenchmarkDemos`, `cld_bDoNotGenerateContacts`, `cld_bHullsIntersect`, `cld_bRenderCollisionMeshFeatures`, `cld_bRenderSingleCollisionMeshNode`, `cld_bRenderSplitPlanes`, `cld_iCollisionMeshNodeToRender`, `dbg_bCallDebugFuncs`, `dbg_bLogTransitionStack`, `dbg_bShowFreeMemory`, `dbg_bShowMemConsumption`, `dbg_bShowReferences`, `drn_ctDepthBufferFaces`, `drn_pixDepthBufferHeight`, `drn_pixDepthBufferWidth`, `dsd_iDefaultAdapter`, `dsd_iSoftwareProcessing`, `en_bAllowClientDelete`, `gfu_colCurrentConstant`, `gfx_bFullScreen`, `gfx_bHDRRendering`, `gfx_bMaximized`, `gfx_bMultiMonDisabled`, `gfx_bNoAlphaBlending`, `gfx_bNoAlphaTesting`, `gfx_bNoStaticGeometry`, `gfx_bOutputGPUPrograms`, `gfx_bRelaxedOcclusionTest`, `gfx_bSimulatedFullScreen`, `gfx_ctMaxPixelProgramBooleanConstants`, `gfx_ctMaxPixelProgramFloatConstants`, `gfx_ctMaxPixelProgramIntegerConstants`, `gfx_ctMaxVertexProgramBooleanConstants`, `gfx_ctMaxVertexProgramFloatConstants`, `gfx_ctMaxVertexProgramIntegerConstants`, `gfx_ctMonitors`, `gfx_ctTextureUnits`, `gfx_ctTriangles`, `gfx_ctVertices`, `gfx_fBrightness`, `gfx_fMaxTextureLODBias`, `gfx_iAntiAliasing`, `gfx_iFinish`, `gfx_iMaxAllowedPixProgVer`, `gfx_iMaxInputStreams`, `gfx_iPixelProgramVersion`, `gfx_iRefreshRate`, `gfx_iVertexProgramVersion`, `gfx_iWaitVSyncs`, `gfx_pixCurrentResHeight`, `gfx_pixCurrentResWidth`, `gfx_pixMaxRenderTargetSize`, `gfx_pixMaxTextureSize`, `gfx_pixMaxVolumeTextureSize`, `gfx_pixWinPosX`, `gfx_pixWinPosY`, `inp_bInvertMouseY`, `lmp_bAllowAnisotropy`, `lmp_iBaseMip`, `lmp_iQuality`, `men_bShowHiddenKeys`, `net_bBlockStockCleanup`, `net_bClientsMayPause`, `net_bReadUpdateCollectStrings`, `net_bSteamGameserver`, `net_iServerPort`, `net_ulServerAddress`, `ogl_bForcePixelProgramPartialPrecision`, `onl_bAutoLogin`, `phy_bDisableSphereInertiaForcing`, `phy_bFrictionlessContact`, `phy_bTransferAngularMomentum`, `phy_fBallCsp`, `phy_fGlobalCsp`, `phy_fJointFriction`, `plp_bClearAchievementProgress`, `prf_bShowFPS`, `prf_bShowFPSGraph`, `prf_bShowGeomteryInfo`, `prf_iLineOffset`, `ray_fMinDistance`, `ray_fRayRadius`, `rcts_bDebugNegotiations`, `rcts_bLocalMode`, `ren_bEffectOcclusion`, `ren_bFreezeVisibility`, `ren_bInverseDepthSort`, `ren_bNoPuppets`, `ren_bOpaqueOnly`, `ren_bShowOccludees`, `sam_bSkipMovies`, `scc_bAllowCompile`, `scc_bForceCompile`, `sfx_ctAdapters`, `sfx_slMaxFrequency`, `sfx_slMinFrequency`, `sfx_ulFlags`, `shd_bShowLightbox`, `shd_bShowPolys`, `shd_bShowTexture`, `sim_bReportMemoryUsage`, `sim_bReportOpenedFiles`, `sim_fSyncRate`, `soni_ctSteamStats`, `tex_bColorizeMipmaps`, `tex_fLODBias`, `tex_iBaseMip`, `tex_iQuality`, `tex_iReportAnomalies`, `tga_bReportLoadingToTexture`.

Variables that are registered but not exported (most `sam_` ones, `sam_iEnableCheats` among them) have no readable symbol and their initial values were not read.

Where `SafeMode.cfg` differs from the module, for example `tex_iMaxSize` (8 there, 11 here), the file wins while safe mode is on.

## Commands (functions)

The modules export **plain functions** with a lowercase module prefix. They are the console's command vocabulary (the editor's console line "cycles through commands that start with typed letters" and keeps a history: `help-digest.md`). Console-callability is **inferred** from the naming convention and from `svcStartService(...)` being used in scripts; the signatures are not recoverable from names alone. Groups (names only):

| Prefix | Examples (all exist as names) | Purpose |
|---|---|---|
| `svc…` (23) | `svcStartService`, `svcStopService`, `svcRestartService`, `svcEnumerateServices`, `svcFindService`, `svcIsServiceStarted`, `svcChangeRunLevel`, `svcGetCurrentRunLevel`, `svcDisableService` | the **service manager**: named services with **run levels** and priorities, started and stopped from scripts |
| `con…` (38) | `conPrintF`, `conInfoF`, `conWarningF`, `conErrorF`, `conFatalErrorF`, `conDebugF`, `conTraceF`, `conLogF`, `conOpenLog`, `conBackupLog`, `conSetOutputFilter`, `conGetLine`, `conGetLinesCount`, `conAddLineCallback` | console output with **message types** (print, info, warning, error, fatal, debug, trace, log), a log file with backup, an output filter, line callbacks for UIs |
| `dbg…` | `dbgDumpEntityState`, `dbgDumpMemoryInfo`, `dbgDumpReferences`, `dbgDumpScriptStack`, `dbgDumpIDENTs`, `dbgShowMemUsage`, `dbgMakeFatalError` | diagnostics (dumps, forced faults for testing) |
| `prf…` (13) | `prfDumpProfile`, `prfReset`, `prfReportResults`, `prfCalcFPS`, `prfEnableExternalProfiler` | profiler control (`prfDumpProfile` works only when `prf_bShowProfiler` is on: the module's own message) |
| `sim…` (21) | `simPause`, `simUnPause`, `simRequestPause`, `simIsPaused`, `simJogForward`, `simGetStep`, `simNow`, `simLoad_t`, `simSave_t`, `simStart_t`, `simStop`, `simChangeWorld` | simulation control: pause, single-step ("jog"), load/save a world |
| `dem…` (3) | `demStartDemoRecording`, `demStopDemoRecording`, `demIsRecordingDemo` | **demo recording** (replay files; `sam_strDemoFile`, `sam_bLoopDemo`, `sam_bStartDemoPlayback`) |
| `sam…` | `samNextMap`, `samRestartMap`, `samRespawnInPlace`, `samKickPlayer`, `samKickClient`, `samBanPlayer`, `samBanClient`, `samBanIP`, `samTimeBan…`, `samUnBan…`, `samShowBanList`, `samIsCoop`, `samIsDeathmatch`, `samIsSinglePlayer`, `samIsMultiplayer`, `samSetGiveAllWeaponsFlags`, `samTestGfxPerformance`, `samGetModName`, `samGetModVersion`, `samGetVersion` | **server administration** (kick, ban by player, client or address, timed ban, ban list), map flow, game-type queries, a cheat-flag setter, version queries; plus many `samDbg…` drawing helpers (debug lines, boxes and text in the world) |
| `ser…` (8) | `serKickClient`, `serBanClient`, `serBanIP`, `serTimeBanClient`, `serUnBanClient`, `serShowBanList` | the same ban and kick set at the lower (engine) layer |
| `inp…` | `inpGetControlByName`, `inpGetControlName`, `inpGetControlText`, `inpGetControlValue`, `inpGetDevicesCount`, `inpGetDeviceByName`, `inpEnableDevice`, `inpDisableDevice`, `inpStartExclusiveMode`, `inpSubstituteCommands`, `inpUsingGamepad`, `inpLoadVibroEffects`, `inpPollValues`, `inpResetValues` | the **input layer**: devices have named **controls** with a value and a display text; `inpSubstituteCommands` suggests that bound text containing command names is expanded at poll time |
| `net…` | `netIsServer`, `netIsClient`, `netIsHost`, `netIsLocal`, `netIsRemote`, `netIsDemoPlayback`, `netGetServerName`, `netStep` | session role queries |
| `onl…` (100) | online (Steam and lobby) functions | out of scope (`T08`, online services) |

The **admin** set (kick/ban/vote) and the **cheat level** `sam_iEnableCheats` are the multiplayer-relevant commands; no cheat names appear in any script; the cheat input commands are listed below.

### Which functions the console knows, and the cheat commands (T01-081, medium)

`Engine.dll` and `Sam2Game.dll` carry a symbol table that declares functions to the script system with their return type and parameter names; that is how the console can call them (the table is read from the module's strings, the calling itself was not traced). Declared there:

- **Game:** `samNextMap`, `samRestartMap`, `samKickPlayer`, `samKickClient`, `samBanPlayer`, `samBanClient`, `samBanIP`, `samTimeBanPlayer`, `samTimeBanClient`, `samTimeBanIP`, `samUnBanPlayer`, `samUnBanClient`, `samUnBanIP`, `samShowBanList`, `samListPlayers`, `samEnableItem`, `samEnableAllItems`, `samDisableItem`, `samListAllItems`, `samListDisabledItems`, `samGetGameInfoEntity`, `samGetLocalPlayer`, `samGetClosestPlayer`, `samGetDistanceToClosestPlayer`, the `samVote...` family, `samStartGame`, `samStartServer`, `samStartClient`, `samRestartServer`, `samStopGame`, `samPauseGame`, `samSaveGame`, `samLoadGame`, `menShowScreenName`, `menStoreGadgets`, `gfxRestart`, `gfxTestPerformance`, and the `mac...` level-script functions.
- **Engine:** the `mth...` mathematics, `res...` resource dumps, `prf...` profiler, `bmk...` benchmark, `net...` and `rcon...` dumps, `con...` messages, `texInfo`, `texReloadTextures`, `gfxInfo`, `strCurrentLocale`, `strReloadTransTables`, `macStartDemoRecording`, `macStopDemoRecording` and the `mac...` vector helpers.

**Cheats are not console commands.** They are **input commands** bound to keys and read by the player brain each step: `plcmdGiveAll`, `plcmdGodMode`, `plcmdAddLife`, `plcmdGhost`, `plcmdFly`, `plcmdAutoAiming`, `plcmdInvisible`, `plcmdKillAll`, `plcmdTurbo`, `plcmdToggleSlomo`, `plcmdToggleScreenSize`, with `plcmdDoubleRTF` and `plcmdHalveRTF` for the time factor. The third person view is `plcmdThirdPersonView` and takes the same path. The cheat menu calls the same functions (`menu-classes-shell.md`).

## Remote console (RCON)

The engine includes a **remote console**: a client and server that exchange command text. The shipped scripts start it through services:

- **`Service.RConServer_Local`** and **`Service.RConClient_Local`**: an in-process transport; `autoexec.cfg` starts both "to allow entering console commands" (this is what makes the in-game console usable).
- **`Service.RConServer_File`**: a **file-based transport**, started by the Xbox script ("allows rcon from PC"); the file names are patterns of the form `<prefix>_C2S.rcon` (client to server), `<prefix>_S2C.rcon` (server to client), `NewClient.rcon` and `ServerActive.rcon`.
- **`Service.RConServer_Telnet`**: a **telnet** server; named in `DedicatedServer.exe`, which is how a dedicated server is administered remotely.
- Variables: `rcon_slMaxBufferSize` (4096 on the Xbox, 0 in stealth mode: no buffer), `rcts_bLocalMode`, `rcts_strAdminPassword` (empty in `user.cfg`, i.e. **no password** by default), `rcts_strWelcomeNote`, `rcts_bDebugNegotiations`.
- Classes in the module: base, local, file and telnet protocols and sessions, an input line with history, a command list, a buffer.

For a reimplementation: a **console with history and tab completion** is needed for development (T03-015) and a **local** transport is enough; a network RCON is optional (the dedicated server could expose an authenticated one later; T08-020).

## Profiles

- **Folder and file** (T01-081): `Content/<mod>/PlayerProfiles/<folder>/`, with `Profile.txt` (the name) and `Profile.dat`, a signed stream (16-byte header, 8,192-byte blocks each followed by a 4-byte check value) around a CTSEMETA container with a `CPlayerProfile` object and `CInputBindingsData` command lists (`save-game.md`; the layout our importer reads, `ss2-app` `controls`; not checked against a file on this machine).
- A **player profile** is a saved set of per-player settings. The profiles live in a **`PlayerProfiles/` folder** (a string of `Sam2Game.dll`), each presumably as **`Profile.dat`** (strings `/PlayerProfiles/` in `Sam2Game.dll`, `/Profile.dat` in `Engine.dll`); the folder is created at run time under the user's data area and is **not part of the install**. `plp_iMaxPlayerProfiles` limits their number (**4** on the Xbox; the PC value is not in the data), `plp_strActiveProfile` is the active one (`<noprofile>` is the display string when none is selected), `plp_bClearAchievementProgress` is a reset switch.
- **Screens**: profile selection (a scroll list), "new profile" (a name entry), "change name", and the **profile settings** menu with five links: **change name**, **keyboard & mouse controls** (`CMSCustomizeKeys`, the key table), **controller controls**, **advanced options**, **multiplayer characters** (which character a player uses in deathmatch).
- **What a profile stores** (from the settings screens, `menus-tables.md`; the file layout is unknown):

| Setting (screen text) | Values |
|---|---|
| Sensitivity (slider), dead zone of the controller (slider) | numbers |
| Invert look | yes / no |
| Mouse smoothing | yes / no |
| Auto aiming; controller auto aim | yes / no (a new profile: no) |
| Auto-centre view | yes / no |
| Auto weapon change | yes / no / **only if stronger** (a new profile: yes) |
| Use auto jump | yes / no (`player-rules.md`: on in single player, off in multiplayer; a new profile: yes) |
| View bobbing | yes / no (a new profile: yes; it is the lean of the view only) |
| Prefer 3rd-person view | no / yes |
| Flip fire buttons | yes / no (a new profile: yes, so that the left mouse button fires the left hand) |
| Weapons list | horizontal / vertical (the names `sam_aiWeaponsMenuDirAndOrder`, `samGetWeaponsMenuDir/Order` probably belong to it) |
| Crosshair colour | white, red, green, blue, yellow, cyan, magenta, black |
| Crosshair texture | 18 choices (0 to 17); crosshair size (slider) |
| Puppet radar | no, right top, right middle, right bottom, center bottom, left middle; radar offset Y (slider) |
| Controller **axis controls** preset | standard, lefty, beginner, lefty beginner |
| Controller **button controls** preset | custom, default, standard, standard A, alternative, lefty, standard B, alternative B |

- **Single-player settings** screen (a game set-up, not stored in the profile): difficulty (Tourist, Easy, Normal, Hard, Serious; `player-rules.md`), **use lives**, **use combo weapons**, **enable sprinting**, **enable rocket jumping**, **enemy multiplier** (none, 2× to 11×) and **enemy max multiplier** (50 % to 1000 %: 18 steps); a warning says these "may have detrimental effects on performance and gameplay". These are mod-like options of the retail game, to be reproduced as game-rule flags (`samIsUsingLives` exists as a query).

## Key bindings

- **The default key assignments are not in the data: they are in the code** of `Sam2Game.dll` (table below). The custom-keys gadget (`CMenuGadgetCustomKeysLayout`, in `CMSCustomizeKeys` and `CMSCustomizeButtons`) only has an up/down scroll and a caption; the chosen bindings are written to the profile. The console prints `"%1 rebound to %2 for profile %3"` after a rebinding (action, control, profile).
- **Bindings are per profile and per device.** The input layer names every control of every device (keyboard, mouse, gamepads; `inpGetControlName`, `inpGetControlText`), and the name of `men_bShowHiddenKeys` suggests a switch that shows controls the menu normally hides.
- **Gamepad**: the controller screen shows a picture of a pad with labels on **Start, Back, Black, White, Red, Green, Blue, Yellow, D-pad (4), left and right thumb and trigger, and left and right trigger arrows** (the Xbox pad: the *colour* buttons are the A, B, X, Y buttons, Black and White are the extra buttons). Presets are chosen by name (lists above); `Custom` means "use the custom table".
- **Vibration** is a separate effect set (`fx.md`: `.vfx`).

### Default bindings (T01-078)

Read from the binding lists in the code (command, control, device). Confidence **medium**: the lists are read whole, but which of them a new profile takes was not traced.

| Action (command) | Keyboard and mouse |
|---|---|
| Move forward / back, strafe left / right | `W` / `S`, `A` / `D` |
| Look (`plcmdH`, `plcmdP`) | mouse axes and the arrow keys |
| Jump, duck | `Space`, `Left Control` |
| Fire, secondary fire, grenade | mouse buttons 1, 2, 3 |
| Next / previous weapon | wheel up / down, also `B` / `V` |
| Weapon slots 1 to 9 | `1` to `9` |
| Use / show way points | `F` and `Enter` |
| Reload, choose left weapon, combo weapons | `R`, `Left Alt`, `Z` |
| Sprint, toggle sprint | `Left Shift`, `X` |
| Third person, talk, Netricsa | `H`, `T`, `Tab` |
| Quick save, quick load | `F6`, `F9` |
| Start / stop demo recording | `F7` / `F8` |
| Vote yes / no | `F3` / `F4` |
| Start next level, weapon adjusting | `F2`, `N` |
| Reset world: current chapter, first, previous, next | `Backspace`, `\`, `Page Up`, `Page Down` |
| Store / restore favourite chapter | `Home` / `End` |
| Time slower / faster | `[` or `Num -`, `]` or `Num +` |
| Cheats: turbo, give all, god, add life, ghost, fly, auto aim, invisible, kill all | `J`, `O`, `G`, `Insert`, `Y`, `L`, `U`, `I`, `K` |
| Cheats: slow motion, screen size | `Num *`, `Num /` |
| Menu; menu or leave a test; screenshot | `F10`; `Escape`; `F11` |
| Debug settings (with a running game or cheats) | `.` |

**Gamepad, default set:** A jump, B Netricsa, X toggle sprint, Y use, shoulders previous / next weapon, left / right trigger secondary / primary fire, left stick click duck, D-pad up grenade, down third person, left combo weapons, Start the menu. The code holds seven such button lists (as many as the named presets other than `custom`; which list is which name was not traced) and four shorter lists, presumably the axis presets (not read). One other button list, for example, has B grenade, X use, Y Netricsa and nothing on the D-pad.


## What is not in the data

1. Which default list a new profile takes, what the named controller presets change, and the value of `plp_iMaxPlayerProfiles` on PC.
2. The initial values of the variables that are registered but **not exported** are not read (the exported ones are above). Ranges have no central table: code clamps a value where it uses it, for example `tex_iQuality` and `lmp_iQuality` 0 to 3, `tex_iBaseMip` 0 to 4, `tex_iMaxSize` 5 to 15, `ren_iDynamicShadowQuality` 0 to 3, `ren_pixDynamicShadowSize` 64 to 1,024 rounded to a power of two.
3. The arguments the console passes to each declared function, and the access level of each.
4. The wire format of the remote console (out of scope).

## Reader invariants

1. A script is a list of sections; a statement is `name = value;`, a call `fn(args);`, or an `if … else …` block; `//` starts a comment; a float may end with `f`; strings are double-quoted; whitespace and line ends (CRLF or LF) are insignificant.
2. An assignment to an unknown name is **not an error that stops the game** (the stale `sha_bAllowOffsetMapping` line is in a shipped script): log and continue.
3. The mod selection is `CURRENTMOD = <file> ;` from `Content/CurrentMod.txt`, else `Content/DefaultMod.txt` (`SeriousSam2.mod`).
4. Profiles hold **per-player** options; game rules (difficulty, lives, combo weapons, sprinting, rocket jumping, enemy multipliers) belong to the **game set-up**.

## Test vectors

- `SafeMode.cfg`: 112 assignments; `gfx_pixResWidth = 1024;`, `gfx_pixResHeight = 768;`, `ren_fNearClipPlaneDistance = 0.1;`, `snd_fMovieVolume = 1;`.
- `user.cfg` = `[Engine] ` + `rcts_strAdminPassword=""` (35 bytes).
- `autoexec.cfg`: `[Engine]` with the two `svcStartService(ident("Service.RConServer_Local" / "Service.RConClient_Local"))` calls (192 bytes).
- `autoexec_xbox.cfg` assignments: `rcon_slMaxBufferSize = 4096;`, `crm_fDistanceBias = 0.8f;`, `crm_fDensityBias = 0.6f;`, `plp_iMaxPlayerProfiles = 4;`, `inp_fYLookSensitivity=0.75;`.
- `DefaultMod.txt` ends with `CURRENTMOD = SeriousSam2.mod ;`.
- Name counts: **450** names in **40** families (`console-variables.md`); service names `Service.RConServer_Local`, `Service.RConClient_Local`, `Service.RConServer_File`, `Service.RConServer_Telnet`.
