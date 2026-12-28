//! Every way a block is mixed gives, to the last bit, what the plain loop below gives.

use super::*;

/// The loop all the ways stand for: one frame after another, everything worked out anew at each.
fn plain(
    buffer: &SampleBuffer,
    kernel: &SourceKernel,
    params: &PlayParams,
    cursor: &mut f64,
    stop: &mut Stop,
    ctx: &BlockCtx,
    (out, around): (&mut [f32], &mut [f32]),
) -> bool {
    let end = buffer.frames();
    let samples: Vec<f32> = (0..buffer.samples.len())
        .map(|i| buffer.samples.get(i).unwrap())
        .collect();
    let step = f64::from(params.pitch) * f64::from(buffer.rate) / ctx.mixer_rate;
    let channels = usize::from(buffer.channels);
    for f in 0..ctx.frames {
        if *cursor >= end as f64 {
            if !params.looped || end == 0 {
                return true;
            }
            *cursor %= end as f64;
        }
        let gains: Gains = ctx.gains(f, stop);
        if ctx.mixing {
            let i = *cursor as usize;
            let frac = *cursor - i as f64;
            let frame = if f64::from(buffer.rate) < ctx.mixer_rate {
                kernel.read(
                    &samples,
                    channels,
                    params.looped,
                    (i, frac),
                    &mut Near::new(),
                )
            } else {
                let next = match i + 1 {
                    next if next < end => next,
                    _ if params.looped => 0,
                    _ => i,
                };
                let sample =
                    |frame: usize, side: usize| samples[frame * channels + side.min(channels - 1)];
                let frac = frac as f32;
                [0, 1].map(|side| sample(i, side) * (1.0 - frac) + sample(next, side) * frac)
            };
            add_frame(out, around, f, frame, &gains);
        }
        *cursor += step;
    }
    false
}

const MIX: u32 = 44_100;
const FRAMES: usize = 64;

/// Noise of whole steps of 16 bits, or of any numbers.
fn noise(frames: usize, channels: u8, rate: u32, steps: bool) -> SampleBuffer {
    let mut seed = 0x2545_f491_u32;
    let samples = (0..frames * usize::from(channels))
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let any = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            if steps {
                Sample::value((any * 32_767.0) as i16)
            } else {
                any
            }
        })
        .collect();
    let buffer = SampleBuffer::new(rate, channels, samples).unwrap();
    assert!(frames == 0 || matches!(buffer.samples, Samples::Steps(_)) == steps);
    buffer
}

/// T06-075: what a file of 8 or 16 bits holds takes 16 bits here and is the same number again; anything else stays as it is.
#[test]
fn samples_are_held_small_only_where_none_of_them_changes() {
    let small = |samples: &[f32]| {
        let held = Samples::from(samples.to_vec());
        assert_eq!(held.len(), samples.len());
        for (i, sample) in samples.iter().enumerate() {
            assert_eq!(held.get(i).unwrap().to_bits(), sample.to_bits(), "{sample}");
        }
        assert_eq!(held.get(samples.len()), None);
        matches!(held, Samples::Steps(_))
    };
    let every: Vec<f32> = (i16::MIN..=i16::MAX)
        .map(|s| f32::from(s) / 32_768.0)
        .collect();
    assert!(small(&every));
    let bytes: Vec<f32> = (0..=255u8)
        .map(|b| (f32::from(b) - 128.0) / 128.0)
        .collect();
    assert!(small(&bytes));
    // Louder than 16 bits can say, finer than their steps, and no number at all.
    for other in [1.0, -1.5, 0.1, 0.5 / 32_768.0, f32::NAN, f32::INFINITY] {
        assert!(!small(&[0.0, 0.5, other]), "{other}");
    }
}

/// The gains of a block: steady, on the way up, and while the game is being suspended.
fn runs() -> [BlockCtx; 4] {
    let (low, high) = (
        [0.1, 0.2, 0.3, 0.05, 0.4, 0.6],
        [0.7, 0.5, 0.9, 0.8, 0.15, 0.25],
    );
    [
        (high, high, 1.0, 1.0),
        (high, high, 0.35, 0.35),
        (low, high, 1.0, 1.0),
        (high, high, 1.0, 0.2),
    ]
    .map(|(from, target, suspend_from, suspend_to)| BlockCtx {
        frames: FRAMES,
        mixer_rate: f64::from(MIX),
        mixing: true,
        from,
        target,
        suspend_from,
        suspend_to,
    })
}

#[test]
fn every_way_of_mixing_a_block_gives_the_samples_of_the_plain_loop() {
    let kernel = SourceKernel::new();
    let mut compared = 0;
    for (rate, steps) in [11_025, 22_050, MIX, 48_000]
        .into_iter()
        .flat_map(|rate| [(rate, false), (rate, true)])
    {
        for channels in [1, 2] {
            // One buffer ends inside the first block, one inside the third; the empty one has nothing to give.
            for length in [0, 40, 150] {
                let buffer = noise(length, channels, rate, steps);
                for (pitch, start) in [(1.0, 0.0), (1.0, 3.25), (1.03, 0.0), (0.7, 11.0)] {
                    for looped in [false, true] {
                        for (stop, pairs) in [(None, 0), (Some((50, 80)), 0), (None, 2)] {
                            for mixing in [true, false] {
                                for mut ctx in runs() {
                                    ctx.mixing = mixing;
                                    let params = PlayParams {
                                        pitch,
                                        looped,
                                        ..PlayParams::sfx()
                                    };
                                    let what = format!(
                                        "{rate} Hz, steps {steps}, {channels} channels, {length} frames, pitch {pitch} from {start}, looped {looped}, stop {stop:?}, {pairs} more pairs, mixing {mixing}"
                                    );
                                    let three_blocks = |mix: Mix| {
                                        let (mut cursor, mut stop) = (start, stop);
                                        // Something is in the block already: a voice adds to it.
                                        let mut out = vec![0.125f32; 2 * FRAMES];
                                        let mut around = vec![0.25f32; pairs * out.len()];
                                        let ended: Vec<bool> = (0..3)
                                            .map(|_| {
                                                mix(
                                                    &buffer,
                                                    &kernel,
                                                    &params,
                                                    &mut cursor,
                                                    &mut stop,
                                                    &ctx,
                                                    (&mut out, &mut around),
                                                )
                                            })
                                            .take_while(|ended| !ended)
                                            .collect();
                                        let bits = |s: &[f32]| -> Vec<u32> {
                                            s.iter().map(|s| s.to_bits()).collect()
                                        };
                                        let left = (ended.len() == 3).then_some(stop);
                                        (
                                            ended.len(),
                                            cursor.to_bits(),
                                            left,
                                            bits(&out),
                                            bits(&around),
                                        )
                                    };
                                    assert_eq!(
                                        three_blocks(mix_buffer),
                                        three_blocks(plain),
                                        "{what}"
                                    );
                                    compared += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(compared, 4 * 2 * 2 * 3 * 4 * 2 * 3 * 2 * 4);
}

type Mix = fn(
    &SampleBuffer,
    &SourceKernel,
    &PlayParams,
    &mut f64,
    &mut Stop,
    &BlockCtx,
    (&mut [f32], &mut [f32]),
) -> bool;
