# The mixer core

`ss2_audio::mixer` (T06-006, T06-013, T06-017) is the **sample arithmetic** of the audio system: voices, buses, ducking, voice management and the sum, with **no audio device and no decoder**. A device callback (T06-001) or the offline renderer calls
`Mixer::render(&mut [f32])` for each block of interleaved stereo frames; decoded samples come from `SampleBuffer`s (mono or stereo `f32` with their own rate) registered under a `SoundId`. It uses the types of the audio contract
(`ss2_audio_api`: `PlayParams`, `Bus`, `Priority`, `VoiceId`, `Listener`, `VoiceUpdate`; RFC 0004).

## Voices

`play(sound, &PlayParams)` returns a `VoiceId` (ids are never reused, so a stale id is harmless). A voice plays its buffer with a **volume**, a **pitch** (the playback rate; a source at another sample rate plays at the right
speed; see "Resampling"), a **bus**, a **priority**, optional **looping** (the cursor wraps by the overshoot, so a fractional step does not drift) and an optional **position**:

- a **2D** voice is centred with an **equal-power** pan (each channel at 0.7071, so a centred sound is not louder than a panned one); **except on the music bus**, where a 2D track plays unpanned (each channel at 1, as the file is);
- a **spatial** voice is attenuated **linearly** from `min_distance` (full volume) to `max_distance` (silent) and panned by where it is relative to the listener (the listener's right is `forward x up`; there is no front-back cue). The linear curve is
  a placeholder: the original game's curves are T01-034 / T06-003.
- gains change by a **ramp across each block**, a new voice fades in over its first block, a stop fades out (`stop(voice, fade_ms)`, never shorter than the declick time, 10 ms by default), and **suspend** (`set_suspended`) fades the output to silence and back over the declick
  time **without dropping voices**: nothing clicks (tested at half way through each ramp, in blocks smaller than the ramp too).

## Resampling (T06-027)

A decoded buffer **below the mixer's rate** (in the install: 254 files at 22.05 kHz and 10 at 11.025 kHz) is read, at any pitch, with the Kaiser-windowed sinc of the output stage's resampler (48 taps, `ss2_audio::resample`), which **suppresses the images above its own Nyquist frequency**: by about 85 dB for a tone at 91 % of that Nyquist (linear interpolation: only a few dB), which itself comes out 0.5 dB down, where the roll-off starts. The last few percent of the source's band fall in the filter's transition and their images are only partly attenuated. It is done **per voice**, on the buffer as decoded: nothing more is held in memory (but one table of about 200 KiB per mixer), a loop wraps inside the kernel and a one-shot sees silence past its ends, and position, loop point, length and end are exactly as before, in source frames. Buffers at the mixer's rate or above, and **streams** (the music), are read by **linear interpolation** as before; so a pitch that steps through a source faster than the mix still aliases, as before. This is our quality choice: whether the original's mixer filters is not known.

## Buses and ducking (T06-017)

`set_bus_volume(bus, v)` for `Master`, `Music`, `Sfx`, `Voice`, `Ui`: clamped to 0 to 1, NaN ignored; a voice hears **its bus times the master** (a voice on the master bus is scaled once). **Ducking** lowers the `Music` bus (default to 90 %, the original's speech attenuation applied to the music too; 50 ms attack, 400 ms release, exponential) while any `Voice` bus voice
is **audible** (a muted one, or one beyond its range, does not duck); a music gain of 1 turns it off. Only music is ducked.

## Voice management (T06-006)

At most `max_voices` voices are mixed (the engine's default is the original's 25: **a mobile tier sets fewer**; the configuration is the tier). The voice policy follows the original's (T06-022). Voices are ranked **higher priority first, then the louder (volume x distance gain, with the bus volumes left out), then the older**, and each is mixed only while (1) fewer than `max_voices` are mixed, (2) its loudness is at least 0.001, and (3) the sum of the loudness of the voices already mixed from the same sound plus its own stays within `max_same_sound` (5, at least 2). A voice that fails is **stopped** when it is a non-looped decoded sound (it fades out over the declick time and does not return, as in the original); a **looped or streamed** voice is virtualized instead: it keeps advancing as if playing, so it is in step when it can be heard again. `Priority::CRITICAL` voices are never limited or capped and do not count (the contract says "must never be culled"). While a speech voice (voice bus, volume above 0.1, audible) plays, the effects bus is lowered by `voice_attenuation` (0.9); the music is lowered to 0.9 by the ducking (it was 30 % until 2026-12-16, which hid the level's first seconds of music under the speech). A 2D voice on the music bus is not panned (the original does not pan its stereo music; the equal-power law took 3 dB off a centred track).
At most 1,024 voices may be alive; `play` refuses the next.

## The offline renderer and golden audio (T06-013)

`render_offline(&mut mixer, frames, block)` renders a number of frames in blocks into one vector; `wav::encode_pcm16` / `encode_f32` write it (`wav::decode` reads back what the renderer writes, for tests; it is **not** the game's `.wav` decoder, T06-002).
`compare(a, b)` and `AudioTolerance` are the audio counterpart of the golden-image tolerance: the **largest single difference** (a click or a dropout) and the **RMS difference** (a level change spread over everything), default 1e-4 and 2e-5. **Deterministic**: voices are visited in id order and all arithmetic is
`f32` (the cursor `f64`), so the same calls give the same samples on one machine and build (a test compares bit for bit); across architectures the last bits may differ, which is why golden tests use a tolerance. The golden test in the repository has **no stored file**: two sines in two places are rendered and compared with the
sum computed independently from the source samples; stored reference files are for scenes that have no closed form (follow-up).

**Stored golden files** (T06-013b, `crates/ss2-audio/tests/golden.rs`, `testdata/audio/golden/`): three scenes with no closed form (a reverb tail, a band-limited resampled voice, a front-blended voice passing the listener), made only from noise and sines, 22,050 Hz stereo 16-bit, about 33 KiB each. A rendering is put through the same 16-bit coding before it is compared, with `AudioTolerance::default` (1e-4, 2e-5 RMS): 0 difference on the machine that wrote the file, at most odd steps of 1/32767 elsewhere; a level change of 0.5% fails. CI's macOS job (aarch64, on pushes to main) is the cross-architecture check. `SS2_AUDIO_REGOLDEN=1` rewrites them.

## Cost

One machine (12th Gen Intel i5-12450HX, release, one thread), linearly interpolated mono sources with pitch and position, blocks of 512 frames (10.7 ms): **8 voices 20 us per block (0.2 % of the time the block lasts), 32 voices 83 us (0.8 %), 128 voices 325 us (3.0 %)**. Not measured on a phone, and the 3D and music parts do not exist yet.

The band-limited read costs more (T06-027; the same machine while it was also busy with other work, 44.1 kHz mix, blocks of 512 frames = 11.6 ms, looped mono voices at pitch 1.01): at 44.1 kHz (linear) **8 voices 54 us, 32 voices 192 us**; at 22.05 kHz (band-limited) **8 voices 278 us (2.4 %), 32 voices 1,022 us (8.8 %)**. Only voices of low-rate sounds pay it (`cargo test --release -p ss2-audio --test mixer cost -- --ignored --nocapture`).

**Each kind of block has a loop of its own** (T06-074, `ss2_audio::mix_block`): a buffer is read as a copy (at the mixer's rate, its own pitch, on a whole frame), along a straight line or through the filter, and the gain is steady, a ramp, or a ramp with a fade-out. The samples are the same to the last bit whichever is taken (the filter's sum was put together differently by T06-076: see below); the tests hold the plain loop to compare with. On the same machine: 25 voices at 44.1 kHz cost **0.8 ms per second of sound** instead of 7.5 (3.4 instead of 7.4 at a pitch of 1.03), 25 at 22.05 kHz 22 ms instead of 31. The conversion to the card's 48 kHz is another 1.3 ms, whatever plays. Not measured on a phone.

**Sounds are held with 16 bits a sample** (T06-075, `ss2_audio::Samples`) when that changes none of them, as for nearly all of the game's files, and as `f32` otherwise. The scale of a sample is a power of two, so it can be applied once to a sum; the filter makes the stretch that a voice reads into `f32` once a block (`resample::Near`), since each output frame reads 48 frames. 32 voices, 512 frames: 8 us (7 with `f32`) copied, 53 to 58 (48) along a line, 480 (490) through the filter.

**The filter's own loop** (T06-076, `resample::SourceKernel::read`): it was ten times the line, and in a fight most voices are low-rate files. Now the stretch is held in a plane for each channel (no taking apart of left and right at every output frame), the weights of two neighbouring rows are blended in the registers that sum (a table of the rows' differences, 200 KiB in all, instead of a 48-weight array written and read back), the channels of a frame share them, the sum is in two chains of four lanes (the even and the odd quads of the window), and the lanes are put together in pairs instead of one after the other (a chain of seven additions that nothing can overlap). Same machine, release, 32 voices, a block of 512, mono, 16 bits, three runs each: at a pitch of 1.01 (a different place of the kernel at every frame) **475 to 487 us before, 262 to 302 after**; at a pitch of 1 (two places of the kernel, no blending) **307 to 311 before, 186 to 228 after**; copied and along a line unchanged (8, 55). The filter is still five times the line: 48 taps a frame is the work, and the code is plain Rust that the compiler turns into the machine's 128-bit instructions (no intrinsics: the same source gives a phone's NEON). **What is heard:** the same to the rounding of the last additions: the largest difference from the former order of the sum, over noise at full scale, mono and stereo, in a loop and not, at every kind of place (inside, at both ends, wrapped), is 2.4e-7 (-132 dB below full scale; the golden files are unchanged), and the loop still equals a plain frame-by-frame sum to the last bit (`resample.rs` and `mix_block_tests.rs`). Not measured: a phone, a stereo file through the filter.

## How it was tested

Seven unit tests (wav, compare) and **36 tests of the mixer** with analytic expectations (constants and sines whose output can be computed by hand): the centre gain, the first-block fade-in, a sine through the mixer within the golden tolerance, pitch by interpolation at 2x and 0.5x (on a ramp steep enough for the tolerance to see interpolation),
a source at another rate, stereo sources, one-shots and loops, panning left, right, ahead, behind and inside the head, the listener turning, linear attenuation at five distances, buses and master, clamping, ducking down and back, only music ducked, silent and critical-muted voice-overs not ducking, the voice limit by loudness, by priority, critical never virtualized, ties to the older voice,
a virtualized voice back in sync, a virtualized one-shot ending, the alive limit, stops with and without a fade, suspend and resume (including blocks smaller than the ramp), bad requests, odd buffers, clipping, determinism and the renderer. **Twenty-five deliberate breakages: fifteen failed a test at once, ten survived my first tests.** Seven of the survivors were real gaps (the declick minimum of a stop, ducking buses other than music, the speed of the resume ramp, a muted critical voice-over counted as speech, loop drift, interpolation, and the clipping threshold) and I added tests until each failed; three are equivalent (a distance exactly at the minimum or maximum, or a ducking time constant of 0).

**A real bug was found by the tests while writing them:** the suspend ramp subtracted a step every block when already at its target, so every voice
slowly faded out; the first run of the tests showed levels at 79 % of the expectation.

## Not covered (follow-ups T06-006b, T06-013b, T06-017b)

- **The device and its thread** are built (T06-001, `docs/AUDIO_DEVICE.md`; `Mixer::play_as` lets the engine's handle name a voice before the mixer thread has seen it), and so are the **decoders** (T06-002). Not here: **streaming** (T06-009), **music** (T06-005), **reverb** (T06-007), the Doppler effect and occlusion, and the original's attenuation curves (T06-003).
- **`impl Audio`** is `ss2_audio::GameAudio` (T06-017b, `docs/AUDIO_DEVICE.md`, "The game's `Audio`"): the engine plus the sound bank, so the contract's `sound(path)` resolves by path. Still not here: the settings screen and file (T10-012); the app suspends on a lost focus (T06-024).
- **Voice tiers wired to quality settings** and **mobile cost** (T06-006b): `max_voices` is a parameter; nothing sets it from a tier, and nothing was measured on a phone.
- **A limiter** (the output is hard-clamped and the clipped samples are counted; a soft limiter would sound better).
