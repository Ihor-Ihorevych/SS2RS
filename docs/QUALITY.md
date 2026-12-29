# Graphics quality

`ss2_render_api::quality` (T04-020) is the **contract for graphics quality**: presets, named per-setting values, and a dynamic-resolution controller. It is device-free logic: no GPU, no window, no clock. The renderer reads a `QualitySettings` to decide what to draw and how well; the settings screen (T10-012) and a console use the same list.

## Presets

`QualityTier` is `Low < Medium < High < Ultra`; `QualitySettings::preset(tier)` gives the values and `QualitySettings::default()` is `High`. `tier_matching()` says which preset the values equal exactly, or `None` for "Custom" (a settings screen shows it after the player changes one value).

| Setting | Low | Medium | High | Ultra |
|---|---|---|---|---|
| `shadows` | off | low | medium | high |
| `texture_detail` | quarter | half | full | full |
| `anisotropy` | 1 | 4 | 8 | 16 |
| `lod_bias` | 2.0 | 1.0 | 0.0 | -0.5 |
| `view_distance` | 0.6 | 0.8 | 1.0 | 1.5 |
| `particle_density` | 0.3 | 0.6 | 0.85 | 1.0 |
| `bloom` | off | on | on | on |
| `render_scale` | 0.7 | 0.85 | 1.0 | 1.0 |
| `dynamic_resolution` | on | on | off | off |
| `max_decals` | 50 | 150 | 400 | 1000 |

**Culling distances and the lower levels (T04-183).** `lod_bias` above 0 and `view_distance` below 1 shorten the distances at which models are no longer drawn, but only for small things: the shortening goes down from the full amount for a placement under 4 m (the diagonal of its box in the world) to none above 12 m, so a building, a tower or a big tree trunk keeps the distance the level's author gave it and fades out as the level says, also on Medium and Low (`ss2_render_api::model_cull::shortening_share`, `docs/LOD.md`). This costs some frame time on the lower levels, +0 to +10 % of a frame (median +3 %) on Medium and +0.6 to +19 % (median +8 %) on Low in the start views of the levels measured on a built-in GPU (offscreen, 1920x1080; the roadmap line T04-183 has the table; nothing was measured on a phone); High and Ultra are unchanged. **Characters are never shortened (T04-184):** an enemy, a villager or another player's body is drawn as far on Low as on High, only at coarser levels of detail.

**These numbers are my first guesses, not measurements.** Nothing was timed on any GPU, and most of the settings control passes that do not exist yet (shadows, anti-aliasing, bloom, decals). A test checks the one property that matters now: **no setting of a lower tier is better than the tier above** (a higher `lod_bias` is coarser).

## Settings by name

`QualitySettings::options()` lists every setting with its kind (`Choice` words, `Range`, `Count`, `Toggle`) in the order a screen shows them; `get(name)` returns the value as text and `set(name, text)` reads it back. Reading is loose (any case, spaces around, `on/true/1/yes`) and checking is strict: an unknown name, a word that is not in the list, a number outside its range, `NaN`, `inf` or a non-integer count is **refused with a message that names the setting and says what it takes, and nothing changes** (tested for 23 bad values). A test sets every option of every preset from its own text and gets the preset back. `validate()` checks values that were assigned to the fields directly.

## Dynamic resolution

`DynamicResolution` is fed one frame time in milliseconds per frame and returns the render scale for the next frame (the UI stays at full resolution; only the 3D scene is scaled).

- It decides on the **average of a window** (8 frames by default), not on single frames; a frame time that is not a positive number (a stall on a window event, `NaN`) is **ignored** and does not count toward the window.
- **Down quickly**: a window over the target (16.7 ms by default) lowers the scale by one step (0.05), **two steps if it is more than 1.5 times too slow**.
- **Up slowly**: a window under 80 % of the target counts as calm; **four calm windows in a row** raise the scale one step. A window in the middle band breaks the run. The scale never goes above the **ceiling** (the player's `render_scale`) or below `min_scale` (0.5), and always sits on the step grid.
- Deterministic: no clock inside; the same frame times give the same scales. In the doctest a scene costing 25 ms at full scale and scaling with the pixel count settles below 0.85 within 200 frames; in the test with 28 ms it ends with a frame under the target and changes the scale at most twice in the last 200 frames (it does not hunt).

The configuration is validated (`DynamicResolutionConfig::validate`).

**What the game feeds it (T04-151, `ss2-app` `gpu_scale.rs`).** Not the wall-clock frame time alone: with the display's sync on a frame is never shorter than one refresh, so the controller could only go down and a hitch while a level loaded kept the picture small for good. On a device that times its passes (`Renderer::gpu_pass_times`) it gets the sum of the passes plus 4.5 ms for what they leave out (the copies between them, the present; 3 to 6.7 ms measured on an Intel UHD), or the wall-clock time where that is over 1.15 times the target (two frames at most) and the GPU was busy for at least 0.6 of it (T04-152: below that the processor is the slow part, and a smaller picture would not make a frame shorter); a level's first frames, before any time has come back, and the menus change nothing; a device without timestamp queries gets the wall-clock time. The game's values are the default's with the step up at 85 % of the target (`gpu_scale::config`). Below render scale 1 FXAA smooths the picture at the size it was drawn at, before the upscale.

## How it was tested

Twenty unit tests and a doctest. Fifteen deliberate breakages: ten failed a test at once, **five survived my first tests**. Four were real gaps (the two exact-threshold comparisons, a zero frame time counted, and the decal bound off by one); I added a test for each and they now fail. The fifth (removing the "below the ceiling" check on the step up) is equivalent: the step is clamped to the ceiling anyway.

## Not covered (follow-up T04-020b)

- **Nothing reads the settings yet**: no renderer pass honours them (shadows, anti-aliasing, bloom and decals do not exist), and `ss2-render` does not render at a scale. The `lod_bias` and `view_distance` hooks belong to T04-024.
- **No settings file and no screen** (T10-012), **no console command** (`r_shadows high` is what `set` is for), and **no auto-detection** of a tier from the GPU (and the frame-time feed from a real frame timer).
- **Presets are unmeasured.** They need tuning on real GPUs, including a phone (Phase 2, T06-006b uses the tier for the voice limit).

## The tiers and the original's five levels (T10-143)

The original offers MINIMUM, LOW, MEDIUM, HIGH and MAXIMUM (`docs/re/menu-classes-options.md` 3.1); its shadow quality goes 0, 1, 2, 3, 3. We have four tiers, Low to Ultra, and they take the text keys of the original's LOW, MEDIUM, HIGH and MAXIMUM, so a language pack translates them (without one they read as ours). MINIMUM has no tier: our lowest tier already has no dynamic shadows and no bloom, and a fifth tier would need values of our own.

**Auto detect quality** (`ss2-render`, `quality_test.rs`) fills the window with blended layers, waits for the GPU and picks a tier from the billions of pixels a second. The original's test also measures vertex throughput and several shaders; our test and the figures that separate the tiers are stand-ins. It runs only when the button is pressed, plans at most 1.5 s, and a software adapter or a failed test takes the tier the adapter's report suggests.

## A card with little memory (T04-157)

**What to set on a card with 1 or 2 GB, in short.** Nothing, on a card that has 2 GB or more: every level of the install fits at every tier, 4K and Ultra included (the most the game asks of the card is 1 GB). On a card with **1 GB**: High at 1920 x 1080 fits (the heaviest level takes 588 MiB of the card); at 3840 x 2160 take Medium (400 MiB), or keep High and set **Texture size** (Options, Video) to Half (734 MiB at 4K, 373 at 1920 x 1080), or leave High as it is and the game takes the anti-aliasing down to 2x itself. On a card with **512 MB** take Low or Medium at 1920 x 1080 (215 and 284 MiB); High does not fit. The card also holds the desktop and its driver's own bookkeeping: the last column of the table is what the driver says the game's process holds (it is a tenth more than the game asks for), and a card with Windows on it has about 150 to 300 MiB less than its label.

**What a level takes** (T04-157; `docs/SCENARIOS.md`, the `vram` tool: all 58 levels at every tier, no window, the tier's own settings with its anti-aliasing: Low none, Medium FXAA, High and Ultra 4x; the numbers are the graphics library's report of what the game asked of the card, in MiB; "before" is `main` at the claim). At 1920 x 1080:

| Tier | Textures before and now (mean level, heaviest) | One level before: mean, heaviest | One level now: mean, heaviest | The driver's count, heaviest |
|---|---|---|---|---|
| Low | 211, 290 and 21, 32 | 358, 477 | 162, 215 | 270 |
| Medium | 211, 290 and 59, 84 | 382, 501 | 216, 284 | 338 |
| High | 211, 290 and 211, 290 | 471, 598 | 452, 588 | 653 |
| Ultra | 211, 290 and 211, 290 | 503, 646 | 503, 646 (heaviest ten: 572, 637) | 689 |

At 3840 x 2160 (the ten heaviest levels; the heaviest one before and now, in MiB): Low 551 and 288, Medium 636 and 400, High 954 and 950, Ultra 1002 and 998 (the driver's count 366, 528, 1037, 1071). The heaviest levels at every tier are `7_7_mental`, `5_1_village`, `1_7_city_metropolis`, `5_2_seasidetownapproaching` and `1_4_approachingcity`; what a level takes is its textures (a half to two thirds at High), its meshes (20 to 30), the render targets of the picture (100 to 140 at 1920 x 1080 with four samples, 500 at 3840 x 2160) and 91 of the interface's pictures. While a level loads the card holds no more than when it has loaded: the old level's textures are dropped before the new one's are sent (the most it held was 576 MiB against 588).

**What was wrong, and is fixed.** (1) **Texture size did not save memory**: Half and Quarter only told the sampler to skip the top levels of a texture, which the card kept all the same. The top levels are now not sent (the pictures of High, Ultra and Low are the same to the byte; Medium differs by under 0.3 of 255 on average, only through the card's anisotropic filter, see `docs/PERF_BUDGETS.md` 5.12): Low takes 32 MiB of textures instead of 290 at the most, Medium 84 (what the option never cut stays: the lens flares', glows', particles' and beams' textures and the cube maps, 7 and 5 MiB in a mean level and 14 and 11 at the most, at Low and Medium). A block-compressed texture whose sides would stop being multiples of four is cut as far as it can be and read from the level asked for. (2) **The menu held what the level had drawn into**: the depth, the multisampled colour, the bloom and the refraction's pictures stayed after a level was left (221 MiB in the menu at 1920 x 1080 after a level, against 50 before the first one, and more at 3840 x 2160); they are now given back with the level (112 MiB in the menu after a level at 1920 x 1080, 164 against 73 at 3840 x 2160: what is left is not the picture's targets). (3) **The weapon had a depth target of its own**: 32 MiB at 1920 x 1080 (127 at 3840 x 2160) with four samples. It now draws into the world's, which it clears first, in every level that has no lens flare (the flares' glare reads the world's depth after the weapon, so a level with flares keeps the second one). (4) A tool and a first-start rule below.

**First start.** The graphics library says nothing of how much memory a card has (`wgpu` 30: a name, ids, a kind and a driver; limits of single objects; the allocator's report counts what the game asked for). The game asks the system, and only about a discrete card: the registry on Windows (`reg query` of the display adapters' `HardwareInformation.qwMemorySize`, run from `System32` by its full path, two queries at the same time that take about 20 ms together), the driver's `mem_info_vram_total` on Linux for a card that writes it. A chip that shares the main memory (an integrated one, an AMD APU, the Steam Deck) is never asked and has no number, whatever the system writes for it: that is only the slice set aside at start (often 512 MiB), and the chip may use the main memory beyond it, so a number would hold its textures back for nothing. A card that does not say is as unknown. The game then starts as it did: High for a discrete card, Medium for an integrated one. When it is known, a card below 384 MiB starts on Low and one below 832 MiB on Medium (the heaviest level at Medium takes 278 MiB, at High 588); with more it is High (Ultra is only ever a choice). The log's first lines say it (`video memory: ... MiB of its own`, or why not); `SS2_VIDEO_MEMORY_MIB=1024` pretends a card of that size to see what it would be given.

**When a level does not fit.** At the start of every level the game gives the textures what the card can spare: three quarters of its memory less the render targets (counted from the window, the render scale and the samples) and 160 MiB for the rest. A texture that would pass that is sent without its top levels, and one the card refuses is tried again smaller before it is drawn grey. When the targets of the picture alone would take more than half the card (a 1 GB card at 3840 x 2160 with four samples), the game starts the level with fewer samples. A mesh or a buffer the card refuses cannot be left out: the game goes back to the list of levels with one plain sentence ("... does not fit in the graphics memory: lower the Texture size in the video options.") and does not close. A render target that cannot be made after a resize (a bigger window) costs, one step at a time, the samples of the multisampling, then a part of the 3D picture's size, then the 3D picture; the player is told once what it was ("The graphics card is short of memory: anti-aliasing went from 4x to 2x. ..."), and the frame goes on. A render-scale target the card refuses means the world is drawn straight at full size, particles it has no room for are not drawn that frame, the weapon is not drawn when its depth cannot be made. `SS2_GPU_REFUSE_OVER_MIB=64` refuses every object over 64 MiB as out of memory without filling anything, to see these on a big card. **Stand-ins:** the sizes of the rules (three quarters, 160 MiB, half) are this project's choice from the numbers above and not the original's; Windows lets a program use more video memory than the card has (it moves the rest to the main memory and slows down), so a level that does not fit is mostly seen as a slow one, and the rules above are what keeps it from getting there.
