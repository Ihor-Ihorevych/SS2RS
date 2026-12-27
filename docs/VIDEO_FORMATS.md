# Video formats: `.ogv` plays, `.xmv` is ignored

Status: the lookup rule (T06-021) and the Theora decoder (T06-010) are in `ss2-video`. The cutscene player
(T06-011) is a separate task.

## The rule

| Extension | Kind | What the engine does |
|---|---|---|
| `.ogv` | Ogg Theora/Vorbis, the PC movie format | played (once the player exists) if the file is in the VFS |
| `.xmv` | Xbox video | **ignored by design**: the cutscene is skipped, with one `warn` log line, no error |
| anything else | unknown | skipped with a `warn` log line (`Unrecognized`) |

The extension is compared ASCII case-insensitively on the last path segment only: `A.XMV` and `a.b.xmv` are `.xmv`;
`.xmv` (a name that is only an extension), `movie.xmv.bak` and a folder called `x.xmv/` are not.

## Why `.xmv` is ignored

`.xmv` is the Xbox console video format. The retail PC install has exactly **one** such file, `demo_02.xmv` (27 MB,
the Xbox demo), next to `demo_02.ogv`, which is the PC movie. No level or episode `.nfo` names it: all 94 movie
references name `.ogv` files (`docs/re/cutscenes.md`). Supporting it would need a proprietary Xbox decoder for no
playable content, so the engine does not try.

## What the engine does when it meets one

`ss2_video::resolve_movie(vfs, reference)` returns a typed, non-fatal `MovieOutcome`:

- a `.xmv` reference gives `MovieOutcome::Skipped { path, kind: VideoKind::Xmv, reason }` and logs
  `WARN ... .xmv is the Xbox-only video format ...; cutscene skipped`. The file need not exist and is never opened,
  so a corrupt or huge one cannot cause harm;
- `level_movies(vfs, nfo)` does this for `INTRO_MOVIE`, `OUTRO_MOVIE` and `EPISODE_MOVIE` of a level or episode
  `.nfo`: the cutscene whose movie is a `.xmv` is skipped and the other movies of the same `.nfo` still resolve;
- `scan_videos(vfs, dir)` lists a folder (the install, a mod folder) and reports each `.xmv` as `VideoKind::Xmv`
  without opening it;
- `ss2-doctor --mod` already accepts only `.ogv` for movie keys (`ss2-vfs` `modcheck`), so a mod that names a `.xmv`
  is reported there as a wrong extension; this task did not change that.

## Real-install count

On the player's install (all patches mounted): **98 `.ogv` and 1 `.xmv`**, nothing else with a video extension, as
the spec says. The data-gated test `real_install_video_counts_match_the_spec` checks this and that the real `.xmv`
resolves to `Skipped` and a real `.ogv` to `Play`.

## Changing this later

To support `.xmv`: add a decoder crate, make `VideoKind::Xmv` playable (`is_playable`, `resolve_movie`), drop
`ignore_reason`, change the `modcheck` extension lists, and replace this page. The classifier and the outcome type
stay, so callers do not change.

## Decoding a `.ogv` (T06-010)

`ss2_video::Movie::open(bytes)` takes the bytes of an `.ogv` (the VFS gives them whole; the biggest movie of the
install is 66 MB) and does one pass over the container: it finds the Theora stream (the first stream whose first packet
is a Theora header; a Vorbis stream is the sound, any other stream is ignored), keeps the three headers, counts the
frames and collects the Vorbis packets. Then `next_frame()` decodes one picture at a time.

- **Decoder:** the `theora-rs` crate (MPL-2.0, pure Rust, no `unsafe`, no dependencies, builds on Windows with no
  extra install). It is a rewrite of libtheora's decoder. **Checked here** against `theora_nrp`, an independent port
  that its author verified byte for byte against libtheora: every frame of two real movies of the install (1,340 and
  438 frames, 640x368, 4:2:0) is identical, and so are the synthetic test movies in `testdata/video/` (4:2:0 cropped,
  4:2:2, 4:4:4). ffmpeg's own Theora decoder differs from both on the first inter frame after each key frame, so it is not
  used as the reference. The encoder half of `theora-rs` is a stub and is not used.
- **Pictures:** `YuvFrame` has three tightly packed 8-bit planes, cropped to the stream's picture area (the real
  movies are 640x368 at 29.97 fps, pixel shape 1:1). `to_rgba` converts one with the BT.601 studio-range matrix that
  Theora streams use. Release builds decode a 640x368 frame in about 3 ms; `Cargo.toml` builds `theora-rs`, `ogg` and
  `ss2-video` with `opt-level = 3` in the dev profile too, so a plain `cargo run` plays smoothly.
- **Time:** frame `n` is due at `n * fps_denominator / fps_numerator` seconds. An empty packet (the encoder's "repeat
  the last picture") still takes its frame time. A frame the decoder refuses is skipped and counted
  (`damaged_frames`) and the frames after it keep their times; a container that breaks halfway ends the movie there.
  A frame of more than 8192 pixels a side, or of more than 8192 by 4608 in all, is refused before the decoder reserves
  memory for it (T06-071): the frame may be larger than the picture shown, and a failed allocation ends the program.
- **Sound:** `audio_ogg()` is the movie's Vorbis packets written as an Ogg file of their own (same packets, same page
  breaks and granule positions). The audio crate plays it through its normal stream path, so the movie's sound uses the
  mixer, the resampler and the volume buses of the game and needs no second decoder.
- **Frame queue:** `Playback` decodes three pictures ahead, shows the picture due at the caller's clock, drops pictures
  the clock has passed (at most six decodes per update, so a slow machine drops frames and never freezes), and says when
  the last picture's time is over. The clock is the caller's: the audio position when the movie has sound.
- **Errors** (`MovieError`) never stop the game: the caller logs and skips the movie.

## Story movies in the game (T06-011, T06-060)

`crates/ss2-app/src/movie_screen.rs` plays a list of movies over the whole window and `app_movies.rs` decides which and when.

| When | What plays | Then |
|---|---|---|
| New game, or the next level of the campaign (after the statistics) | the level's `EPISODE_MOVIE`, then its `INTRO_MOVIE`, once the level has loaded | the world starts |
| The level's exit is taken | the level's `OUTRO_MOVIE` | the statistics, then the next level |
| The campaign's end (`macTheEndSequence`) | the outro, the statistics, then the ending movie it names (`END.ogv`) | back in the level, as before |
| Restart, a loaded save, `--level`, a level picked from the list | nothing | |

Skipping: Esc, Enter, Space, a mouse button, the pad's A, B, Start, Back or a trigger, but only after the movie has played for one second; the picture and sound then fade out in half a second (stand-in length). The movie's `.srt` (in `Movies/`, one folder above `Ntsc/`) names a voice-over `.wav` per cue: the cue starts it, and its text is drawn as a subtitle; the `.crt` credits are drawn at the cue's place on the 640 by 480 screen. A movie that is missing, an `.xmv` or one that cannot be decoded is skipped with a log line, never an error. `SS2_SKIP_MOVIES=1` turns every movie off (the original's `sam_bSkipMovies`); a run with a frame limit (`--smoke-frames`, the headless runs) plays none.

The sound goes through the audio stream path on the interface bus (the mixer keeps that bus while the level is suspended, so the level behind the movie stays quiet). The picture clock follows the audio play position when the movie has sound, and the wall clock when it has not; a window without the focus stops both. A picture is written into **one** GPU image the movie keeps (`Renderer::update_image`, one `write_texture`); a new image is made only for a movie's first picture.

**Volume (T06-061).** The movie's sound (and its voice-over lines) follow the options' **effects volume**, times the fades; the interface bus's own slider is divided out, so the two do not multiply (an interface volume of zero keeps the movie quiet). The original has a movie slider of its own (`snd_fMovieVolume`, `sldMovieVolume`); that slider is not in our options screen yet.

**Opening movies (T06-061).** When an interactive run opens on the menu (no `--level`, no first-run wizard, movies on) `Boot_3rdParty.ogv` (if the install has it) and `Boot.ogv` play first, in that order, as the original does before its menu. The patched install's `Boot.ogv` is the 1080p 59.94 fps Croteam logo; a slow machine drops frames of it. They are skipped like any other movie (after one second, by the same keys) and `SS2_SKIP_MOVIES=1` turns them off.

**Checked on the real install (2026-12-18):** frames of `episode_1.ogv`, `1_1_intro.ogv` and `boot.ogv` decode with correct colours and orientation (no green or garbled planes); the story movies are 640 by 368 (1.739), shown in a 16:9 window with thin bars at the sides and in a 4:3 window with broad bars above and below (unit test `a_real_movie_shape_is_letterboxed_in_16_9_and_4_3_windows`).

Not done: a movie slider in the options, the original's exact fades, subtitle styling options, the movie player on Android's lifecycle (T06-062).
