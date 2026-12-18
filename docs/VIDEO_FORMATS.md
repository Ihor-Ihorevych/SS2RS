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
- **Sound:** `audio_ogg()` is the movie's Vorbis packets written as an Ogg file of their own (same packets, same page
  breaks and granule positions). The audio crate plays it through its normal stream path, so the movie's sound uses the
  mixer, the resampler and the volume buses of the game and needs no second decoder.
- **Frame queue:** `Playback` decodes three pictures ahead, shows the picture due at the caller's clock, drops pictures
  the clock has passed (at most six decodes per update, so a slow machine drops frames and never freezes), and says when
  the last picture's time is over. The clock is the caller's: the audio position when the movie has sound.
- **Errors** (`MovieError`) never stop the game: the caller logs and skips the movie.
