//! Sample-rate conversion: a streaming, polyphase, **windowed-sinc** resampler for interleaved stereo from the mixer's rate to the
//! device's (T06-001), and the same kernel read at any position of a decoded buffer, for sources below the mixer's rate (T06-027).
//!
//! The mixer works at one fixed rate (44.1 kHz, the original's) and the device runs at whatever its driver says (usually 48 kHz),
//! so everything the mixer produces goes through this on its way out. It is a band-limited interpolator: each output frame is a
//! weighted sum of the input frames around its position, with weights from a Kaiser-windowed sinc (about 80 dB of stop-band
//! rejection), so a tone keeps its frequency and level and the images that linear interpolation would add above the input's
//! Nyquist are not there. When the device is slower than the mixer the cut-off drops to the device's Nyquist, so nothing
//! aliases.
//!
//! * **Exact positions.** Output frame `n` sits at input position `n * in_rate / out_rate`, kept as an integer part and a
//!   fraction with the rates reduced by their gcd, so there is no drift however long it runs.
//! * **Streaming.** Input comes in blocks of any size (one frame at a time gives the same samples, bit for bit, as one big block:
//!   tested), so there is no seam at a block edge. The first outputs see silence before the first input frame; the last
//!   `half_width` input frames of a stream are never output (about 0.3 ms): the resampler looks ahead rather than delaying.
//! * **Same rate** is a plain copy.
//! * Not allocation-free (it grows a `Vec`): it runs on the mixer thread, never in the device callback.

use crate::mixer::Sample;

/// Input frames on each side of an output position when the rate is not lowered (so a kernel of `2 * HALF_TAPS` taps).
const HALF_TAPS: usize = 24;
/// The Kaiser window's shape: about 80 dB of rejection.
const KAISER_BETA: f64 = 8.0;
/// The cut-off as a share of the Nyquist frequency of the lower rate: the window's transition band is centred on it, so a tone up
/// to about 18 kHz (at 44.1 kHz) passes untouched and nothing above about 23 kHz (the output's Nyquist at 48 kHz) is let through.
const CUTOFF: f64 = 0.965;
/// The most kernel phases kept; a rate pair that needs more (an odd device rate) interpolates between two neighbouring phases.
const MAX_PHASES: usize = 1024;

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Modified Bessel function of the first kind, order 0 (series).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    let q = x * x / 4.0;
    for k in 1..60 {
        term *= q / (f64::from(k) * f64::from(k));
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
    }
}

/// `(phases + 1) * 2 * half` weights of a Kaiser-windowed sinc that cuts at `cutoff` (a share of the input's Nyquist frequency);
/// row `p` is the kernel for a fraction of `p / phases` of the way from the input frame at the position to the next one.
fn kernel_table(half: usize, phases: usize, cutoff: f64) -> Vec<f32> {
    let taps = 2 * half;
    let mut table = vec![0.0f32; (phases + 1) * taps];
    let i0_beta = bessel_i0(KAISER_BETA);
    for p in 0..=phases {
        let frac = p as f64 / phases as f64;
        let row = &mut table[p * taps..(p + 1) * taps];
        let mut weights = vec![0.0f64; taps];
        for (j, w) in weights.iter_mut().enumerate() {
            // The tap at input offset `k` from the integer part of the position; its distance from the position is `k - frac`.
            let k = j as f64 - half as f64 + 1.0;
            let x = k - frac;
            let r = x / half as f64;
            let window = if r.abs() >= 1.0 {
                0.0
            } else {
                bessel_i0(KAISER_BETA * (1.0 - r * r).sqrt()) / i0_beta
            };
            *w = cutoff * sinc(cutoff * x) * window;
        }
        // Unit gain at DC for every phase, so a level never wobbles with the position.
        let sum: f64 = weights.iter().sum();
        for (dst, w) in row.iter_mut().zip(&weights) {
            *dst = (w / sum) as f32;
        }
    }
    table
}

/// Taps of the [`SourceKernel`].
const TAPS: usize = 2 * HALF_TAPS;
/// Phases of the [`SourceKernel`]: a power of two, so that the positions of 22.05 and 11.025 kHz sources in a 44.1 kHz mix fall
/// exactly on a row. Other positions (a pitch that is not whole) are interpolated between two rows.
const SOURCE_PHASES: usize = 512;

/// The band-limited read of a decoded buffer **at any position**, for a source that is played below the mixer's rate. Unlike
/// [`Resampler`] it keeps no state: the position, the loop and the end stay the voice's own. The table is built once (about
/// 100 KiB), and reading allocates nothing.
pub(crate) struct SourceKernel {
    table: Vec<f32>,
}

impl SourceKernel {
    pub(crate) fn new() -> Self {
        Self {
            table: kernel_table(HALF_TAPS, SOURCE_PHASES, CUTOFF),
        }
    }

    /// The left and right values at `frame + frac` of `samples` (interleaved, 1 or 2 `channels`; a mono source gives both
    /// sides the same). Around the ends a `looped` source wraps round and any other is silent. An empty buffer is silent.
    /// `near` belongs to these `samples` and to nothing else.
    pub(crate) fn read<S: Sample>(
        &self,
        samples: &[S],
        channels: usize,
        looped: bool,
        (frame, frac): (usize, f64),
        near: &mut Near,
    ) -> [f32; 2] {
        let frames = samples.len() / channels;
        if frames == 0 {
            return [0.0; 2];
        }
        // The weights for this fraction.
        let x = frac * SOURCE_PHASES as f64;
        let row = (x as usize).min(SOURCE_PHASES - 1);
        let mu = (x - row as f64) as f32;
        let rows = &self.table[row * TAPS..(row + 2) * TAPS];
        let (k0, k1) = rows.split_at(TAPS);
        let mut between = [0.0f32; TAPS];
        // On a row (every place of a sound at half or a quarter of the rate, at its own pitch) the row is the answer.
        let weights: &[f32; TAPS] = if mu == 0.0 {
            k0.try_into().expect("a row is the kernel's width")
        } else {
            for ((w, a), b) in between.iter_mut().zip(k0).zip(k1) {
                *w = a + (b - a) * mu;
            }
            &between
        };
        // The input frames the kernel reaches: `frame - HALF_TAPS + 1 ..= frame + HALF_TAPS`.
        let edge;
        let window = match (frame + 1).checked_sub(HALF_TAPS) {
            Some(first) if first + TAPS <= frames => near.window(samples, channels, first),
            _ => {
                edge = edge_window(samples, channels, looped, frame);
                &edge[..TAPS * channels]
            }
        };
        if channels == 1 {
            let mono: &[f32; TAPS] = window.try_into().expect("the window is the kernel's width");
            let v = dot(weights, mono);
            [v, v]
        } else {
            let (mut left, mut right) = ([0.0f32; TAPS], [0.0f32; TAPS]);
            for ((l, r), f) in left
                .iter_mut()
                .zip(&mut right)
                .zip(window.as_chunks::<2>().0)
            {
                [*l, *r] = *f;
            }
            [dot(weights, &left), dot(weights, &right)]
        }
    }
}

/// The stretch of a buffer that a voice reads just now, as the filter takes it: every output frame reads most of the samples that
/// the one before it read, and they are made into `f32` once.
pub(crate) struct Near {
    /// Which sample of the buffer the first one is.
    from: usize,
    len: usize,
    samples: [f32; Near::MOST],
}

impl Near {
    /// Half a block of the mixer's of a sound at half its rate, mono, and the filter's width.
    const MOST: usize = 512;

    pub(crate) fn new() -> Self {
        Self {
            from: 0,
            len: 0,
            samples: [0.0; Self::MOST],
        }
    }

    /// The `TAPS` frames of `samples` from `first` on, which are all there.
    #[inline]
    fn window<S: Sample>(&mut self, samples: &[S], channels: usize, first: usize) -> &[f32] {
        let (from, to) = (first * channels, (first + TAPS) * channels);
        if from < self.from || to > self.from + self.len {
            let ahead = &samples[from..];
            for (near, sample) in self.samples.iter_mut().zip(ahead) {
                *near = sample.value();
            }
            (self.from, self.len) = (from, ahead.len().min(Self::MOST));
        }
        &self.samples[from - self.from..to - self.from]
    }
}

/// The kernel's input frames around `frame` when they reach past an end of the buffer: wrapped for a loop, silence otherwise.
fn edge_window<S: Sample>(
    samples: &[S],
    channels: usize,
    looped: bool,
    frame: usize,
) -> [f32; 2 * TAPS] {
    let frames = (samples.len() / channels) as i64;
    let mut window = [0.0f32; 2 * TAPS];
    for (j, dst) in window[..TAPS * channels]
        .chunks_exact_mut(channels)
        .enumerate()
    {
        let at = frame as i64 + j as i64 + 1 - HALF_TAPS as i64;
        let at = if looped { at.rem_euclid(frames) } else { at };
        if (0..frames).contains(&at) {
            let at = at as usize;
            for (dst, sample) in dst.iter_mut().zip(&samples[at * channels..]) {
                *dst = sample.value();
            }
        }
    }
    window
}

/// The sum of `weights[j] * samples[j]`, in eight lanes so that the compiler can use vector instructions.
#[inline]
fn dot(weights: &[f32; TAPS], samples: &[f32; TAPS]) -> f32 {
    const LANES: usize = 8;
    let mut lanes = [0.0f32; LANES];
    for (w, s) in weights
        .as_chunks::<LANES>()
        .0
        .iter()
        .zip(samples.as_chunks::<LANES>().0)
    {
        for i in 0..LANES {
            lanes[i] += w[i] * s[i];
        }
    }
    lanes.iter().sum()
}

/// A streaming stereo resampler. See the module documentation.
pub struct Resampler {
    in_rate: u32,
    out_rate: u32,
    /// The rates divided by their gcd: the position advances by `in_red / out_red` input frames per output frame.
    in_red: u64,
    out_red: u64,
    /// Same rate: copy.
    identity: bool,
    /// Input frames on each side of the position (the kernel has `2 * half` taps).
    half: usize,
    /// Kernel phases (rows of the table, one more row follows for the interpolation).
    phases: usize,
    /// `(phases + 1) * 2 * half` weights; row `p` is the kernel for a fraction of `p / phases`.
    table: Vec<f32>,
    /// Buffered input (interleaved stereo); frame `i` of it is absolute input frame `base + i`.
    buf: Vec<f32>,
    base: i64,
    /// The position of the next output frame: absolute input frame, and the fraction `frac_num / out_red`.
    pos: i64,
    frac_num: u64,
}

impl Resampler {
    /// A resampler from `in_rate` to `out_rate` frames per second. `None` for a rate of 0.
    pub fn new(in_rate: u32, out_rate: u32) -> Option<Self> {
        if in_rate == 0 || out_rate == 0 {
            return None;
        }
        let g = gcd(u64::from(in_rate), u64::from(out_rate));
        let (in_red, out_red) = (u64::from(in_rate) / g, u64::from(out_rate) / g);
        let identity = in_rate == out_rate;
        // Below the input's rate the kernel is stretched so that it still cuts at the output's Nyquist.
        let scale = (f64::from(out_rate) / f64::from(in_rate)).min(1.0);
        let half = (HALF_TAPS as f64 / scale).ceil() as usize;
        let phases = usize::try_from(out_red).map_or(MAX_PHASES, |p| p.min(MAX_PHASES));
        let taps = 2 * half;
        let table = if identity {
            vec![0.0; (phases + 1) * taps]
        } else {
            kernel_table(half, phases, CUTOFF * scale)
        };
        Some(Self {
            in_rate,
            out_rate,
            in_red,
            out_red,
            identity,
            half,
            phases,
            table,
            // Silence before the first input frame, as far back as the first kernel reaches.
            buf: vec![0.0; 2 * (half - 1)],
            base: -(half as i64 - 1),
            pos: 0,
            frac_num: 0,
        })
    }

    /// The input rate.
    pub fn in_rate(&self) -> u32 {
        self.in_rate
    }

    /// The output rate.
    pub fn out_rate(&self) -> u32 {
        self.out_rate
    }

    /// An upper bound on the output frames `process` appends for `input_frames` more input frames (for sizing a ring).
    pub fn max_output_frames(&self, input_frames: usize) -> usize {
        (input_frames as u128 * u128::from(self.out_red)).div_ceil(u128::from(self.in_red)) as usize
            + 2
    }

    /// Feed interleaved stereo `input` and append every output frame that can be computed now to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let input = &input[..input.len() - input.len() % 2];
        if self.identity {
            out.extend_from_slice(input);
            return;
        }
        self.buf.extend_from_slice(input);
        let taps = 2 * self.half;
        let half = self.half as i64;
        loop {
            // The kernel for this position reaches input frames `pos - half + 1 ..= pos + half`.
            let end = self.base + (self.buf.len() / 2) as i64;
            if self.pos + half >= end {
                break;
            }
            let first = usize::try_from(self.pos - half + 1 - self.base)
                .expect("the buffer keeps everything the kernel reaches");
            let window = &self.buf[first * 2..(first + taps) * 2];
            // Which row, and how far towards the next one.
            let x = self.frac_num as f64 * self.phases as f64 / self.out_red as f64;
            let row = (x as usize).min(self.phases);
            let mu = (x - row as f64) as f32;
            let k0 = &self.table[row * taps..(row + 1) * taps];
            let (mut l, mut r) = (0.0f32, 0.0f32);
            if mu == 0.0 || row == self.phases {
                for (w, f) in k0.iter().zip(window.as_chunks::<2>().0) {
                    l += w * f[0];
                    r += w * f[1];
                }
            } else {
                let k1 = &self.table[(row + 1) * taps..(row + 2) * taps];
                for ((w0, w1), f) in k0.iter().zip(k1).zip(window.as_chunks::<2>().0) {
                    let w = w0 + (w1 - w0) * mu;
                    l += w * f[0];
                    r += w * f[1];
                }
            }
            out.push(l);
            out.push(r);
            self.frac_num += self.in_red;
            self.pos += (self.frac_num / self.out_red) as i64;
            self.frac_num %= self.out_red;
        }
        // Forget what no later kernel reaches.
        let keep_from = self.pos - half + 1;
        if keep_from > self.base {
            let drop = usize::try_from(keep_from - self.base).unwrap_or(0);
            let drop = drop.min(self.buf.len() / 2);
            self.buf.drain(..drop * 2);
            self.base += drop as i64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, freq: f64, amp: f64, frames: usize, offset: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|n| {
                let t = (n + offset) as f64 / f64::from(rate);
                let v = (amp * (2.0 * std::f64::consts::PI * freq * t).sin()) as f32;
                [v, -v]
            })
            .collect()
    }

    fn run(r: &mut Resampler, input: &[f32], chunk: usize) -> Vec<f32> {
        let mut out = Vec::new();
        for c in input.chunks(chunk * 2) {
            r.process(c, &mut out);
        }
        out
    }

    /// Amplitude and phase-free level of `freq` in the left channel by correlating with a sine and a cosine (a one-bin DFT).
    fn level_at(samples: &[f32], rate: u32, freq: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        let frames = samples.len() / 2;
        for n in 0..frames {
            let a = 2.0 * std::f64::consts::PI * freq * n as f64 / f64::from(rate);
            let s = f64::from(samples[2 * n]);
            re += s * a.cos();
            im += s * a.sin();
        }
        2.0 * (re * re + im * im).sqrt() / frames as f64
    }

    #[test]
    fn the_same_rate_is_a_copy_and_zero_rates_are_refused() {
        let mut r = Resampler::new(48_000, 48_000).unwrap();
        let input = sine(48_000, 440.0, 0.5, 300, 0);
        assert_eq!(run(&mut r, &input, 77), input);
        assert!(Resampler::new(0, 48_000).is_none() && Resampler::new(44_100, 0).is_none());
    }

    #[test]
    fn a_tone_keeps_its_frequency_and_level_for_the_common_device_rates() {
        for (in_rate, out_rate) in [
            (44_100u32, 48_000u32),
            (44_100, 96_000),
            (44_100, 88_200),
            (44_100, 32_000),
            (44_100, 22_050),
            (44_100, 47_999),
            (48_000, 44_100),
        ] {
            for freq in [100.0, 1_000.0, 9_000.0, 15_000.0] {
                if freq > 0.45 * f64::from(in_rate.min(out_rate)) {
                    continue;
                }
                let mut r = Resampler::new(in_rate, out_rate).unwrap();
                let input = sine(in_rate, freq, 0.8, in_rate as usize, 0);
                let out = run(&mut r, &input, 500);
                // About one second of output (the look-ahead holds back a few frames).
                let want = out_rate as usize;
                assert!(out.len() / 2 + 120 > want, "{} < {want}", out.len() / 2);
                // Skip the start-up, where the kernel sees the silence before the tone.
                let skip = 100;
                let steady = &out[2 * skip..];
                // The frequency: the one-bin level at the right frequency is the amplitude, and next to it it is not.
                let at = level_at(steady, out_rate, freq);
                let beside = level_at(steady, out_rate, freq * 1.5);
                assert!(
                    (at - 0.8).abs() < 0.004,
                    "{in_rate}->{out_rate} {freq} Hz: amplitude {at}"
                );
                assert!(
                    beside < 0.01,
                    "{in_rate}->{out_rate} {freq} Hz: {beside} next to it"
                );
                // The shape: against the analytic sine at the output's sample times (the position of frame n is n*in/out).
                let mut worst = 0.0f64;
                for n in skip..skip + 2000 {
                    let t = n as f64 / f64::from(out_rate);
                    let want = 0.8 * (2.0 * std::f64::consts::PI * freq * t).sin();
                    worst = worst.max((f64::from(out[2 * n]) - want).abs());
                    // The right channel is the left one inverted.
                    assert!((out[2 * n] + out[2 * n + 1]).abs() < 1e-6);
                }
                assert!(
                    worst < 0.004,
                    "{in_rate}->{out_rate} {freq} Hz: worst error {worst}"
                );
            }
        }
    }

    #[test]
    fn the_output_count_follows_the_rate_ratio_with_no_drift() {
        let mut r = Resampler::new(44_100, 48_000).unwrap();
        let mut out = Vec::new();
        let block = vec![0.0f32; 2 * 441];
        for _ in 0..1000 {
            r.process(&block, &mut out);
        }
        // 441,000 input frames are 480,000 output frames, less what the look-ahead holds back (24 input frames, 27 output).
        let got = out.len() / 2;
        assert!(
            (479_960..=480_000).contains(&got),
            "{got} frames out of 480000"
        );
        assert!(r.max_output_frames(441) >= 480);
    }

    #[test]
    fn the_block_size_makes_no_difference_to_a_single_sample() {
        for (a, b) in [(44_100u32, 48_000u32), (44_100, 22_050), (44_100, 47_999)] {
            let input = sine(a, 1234.0, 0.7, 6_000, 0);
            let reference = run(&mut Resampler::new(a, b).unwrap(), &input, 6_000);
            for chunk in [1usize, 2, 3, 7, 64, 255, 256, 1000] {
                let got = run(&mut Resampler::new(a, b).unwrap(), &input, chunk);
                assert_eq!(got.len(), reference.len(), "{a}->{b} chunk {chunk}");
                assert!(
                    got == reference,
                    "{a}->{b} chunk {chunk}: not bit for bit identical"
                );
            }
        }
    }

    #[test]
    fn no_click_at_a_block_edge() {
        // A sine's biggest step between neighbouring samples is 2*sin(pi*f/fs) times its amplitude; a seam would exceed it.
        let (a, b, freq, amp) = (44_100u32, 48_000u32, 3_000.0f64, 0.9f64);
        let limit = 2.0 * (std::f64::consts::PI * freq / f64::from(b)).sin() * amp * 1.01;
        let input = sine(a, freq, amp, 20_000, 0);
        for chunk in [1usize, 5, 256, 441, 1023] {
            let out = run(&mut Resampler::new(a, b).unwrap(), &input, chunk);
            let mut worst = 0.0f64;
            for n in 1..out.len() / 2 {
                worst = worst.max(f64::from(out[2 * n] - out[2 * n - 2]).abs());
            }
            assert!(
                worst < limit,
                "chunk {chunk}: step {worst} over the sine's own {limit}"
            );
        }
    }

    #[test]
    fn a_constant_stays_constant_in_every_phase() {
        for (a, b) in [(44_100u32, 48_000u32), (44_100, 47_999), (96_000, 44_100)] {
            let mut r = Resampler::new(a, b).unwrap();
            let input = vec![0.25f32; 2 * 4_000];
            let out = run(&mut r, &input, 333);
            for f in out[2 * 80..].as_chunks::<2>().0 {
                assert!((f[0] - 0.25).abs() < 1e-5 && (f[1] - 0.25).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn a_tone_above_the_output_rate_is_not_folded_down() {
        // 30 kHz at 96 kHz down to 44.1 kHz would alias to 14.1 kHz without the lowered cut-off.
        let mut r = Resampler::new(96_000, 44_100).unwrap();
        let input = sine(96_000, 30_000.0, 0.9, 96_000, 0);
        let out = run(&mut r, &input, 1000);
        let steady = &out[2 * 200..];
        let alias = level_at(steady, 44_100, 14_100.0);
        assert!(alias < 0.9 * 0.001, "alias at {alias} (-60 dB is 0.0009)");
    }

    #[test]
    fn a_sound_starts_at_its_first_sample_with_no_delay() {
        // An impulse at input frame 100 comes out at 100 * out/in, not later: the resampler looks ahead instead of delaying.
        let mut input = vec![0.0f32; 2 * 400];
        input[200] = 1.0;
        let out = run(&mut Resampler::new(44_100, 88_200).unwrap(), &input, 400);
        let peak = (0..out.len() / 2)
            .max_by(|&x, &y| out[2 * x].abs().total_cmp(&out[2 * y].abs()))
            .unwrap();
        assert_eq!(peak, 200);
        // The pass-band ends at 96.5 % of the Nyquist frequency, so a one-sample impulse is a little smoothed.
        assert!((0.93..1.0).contains(&out[400]), "{}", out[400]);
    }
}
