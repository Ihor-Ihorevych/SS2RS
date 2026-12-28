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
/// 200 KiB: the rows and the differences between them), and reading allocates nothing.
pub(crate) struct SourceKernel {
    /// `SOURCE_PHASES + 1` rows of the kernel, the last one only for the interpolation after the one before it.
    rows: Vec<[f32; TAPS]>,
    slopes: Vec<[f32; TAPS]>,
}

impl SourceKernel {
    pub(crate) fn new() -> Self {
        let table = kernel_table(HALF_TAPS, SOURCE_PHASES, CUTOFF);
        let rows = table.as_chunks::<TAPS>().0.to_vec();
        let slopes = rows
            .windows(2)
            .map(|pair| std::array::from_fn(|j| pair[1][j] - pair[0][j]))
            .collect();
        Self { rows, slopes }
    }

    /// The left and right values at `frame + frac` of `frames` (a mono source gives both sides the same). Around the ends a
    /// `looped` source wraps round and any other is silent. An empty buffer is silent. `near` belongs to these `frames` and to
    /// nothing else.
    #[inline(never)]
    pub(crate) fn read<S: Sample, const C: usize>(
        &self,
        frames: &[[S; C]],
        looped: bool,
        (frame, frac): (usize, f64),
        near: &mut Near,
    ) -> [f32; 2] {
        const { assert!(C == 1 || C == 2) };
        if frames.is_empty() {
            return [0.0; 2];
        }
        // The weights for this fraction.
        let x = frac * SOURCE_PHASES as f64;
        let row = (x as usize).min(SOURCE_PHASES - 1);
        let mu = (x - row as f64) as f32;
        // The input frames the kernel reaches: `frame - HALF_TAPS + 1 ..= frame + HALF_TAPS`.
        let edge;
        let planes = match (frame + 1).checked_sub(HALF_TAPS) {
            Some(first) if first + TAPS <= frames.len() => near.window(frames, first),
            _ => {
                edge = edge_window(frames, looped, frame);
                edge.each_ref()
            }
        };
        // On a row (every place of a sound at half or a quarter of the rate, at its own pitch) the row is the answer.
        let sums = if mu == 0.0 {
            filter(&self.rows[row], planes)
        } else {
            filter_between((&self.rows[row], &self.slopes[row]), mu, planes)
        };
        [sums[0], sums[C - 1]]
    }
}

/// The stretch of a buffer that a voice reads just now, as the filter takes it: every output frame reads most of the samples that
/// the one before it read, and they are made into `f32` once, each channel on its own.
pub(crate) struct Near {
    /// Which frame of the buffer the first one is.
    from: usize,
    len: usize,
    planes: [[f32; Near::MOST]; 2],
}

impl Near {
    /// Frames: a block of the mixer's of a sound at half its rate, and the filter's width.
    const MOST: usize = 512;

    pub(crate) fn new() -> Self {
        Self {
            from: 0,
            len: 0,
            planes: [[0.0; Self::MOST]; 2],
        }
    }

    /// The `TAPS` frames of `frames` from `first` on, which are all there, a run of them for each of the `C` channels.
    #[inline]
    fn window<S: Sample, const C: usize>(
        &mut self,
        frames: &[[S; C]],
        first: usize,
    ) -> [&[f32; TAPS]; C] {
        if first < self.from || first + TAPS > self.from + self.len {
            let ahead = &frames[first..];
            let ahead = &ahead[..ahead.len().min(Self::MOST)];
            for (c, plane) in self.planes.iter_mut().take(C).enumerate() {
                for (near, frame) in plane.iter_mut().zip(ahead) {
                    *near = frame[c].value();
                }
            }
            (self.from, self.len) = (first, ahead.len());
        }
        let at = first - self.from;
        std::array::from_fn(|c| {
            self.planes[c][at..at + TAPS]
                .try_into()
                .expect("the window is the kernel's width")
        })
    }
}

/// The kernel's input frames around `frame` when they reach past an end of the buffer: wrapped for a loop, silence otherwise.
fn edge_window<S: Sample, const C: usize>(
    frames: &[[S; C]],
    looped: bool,
    frame: usize,
) -> [[f32; TAPS]; C] {
    let count = frames.len() as i64;
    let mut window = [[0.0f32; TAPS]; C];
    for j in 0..TAPS {
        let at = frame as i64 + j as i64 + 1 - HALF_TAPS as i64;
        let at = if looped { at.rem_euclid(count) } else { at };
        if (0..count).contains(&at) {
            for (plane, sample) in window.iter_mut().zip(&frames[at as usize]) {
                plane[j] = sample.value();
            }
        }
    }
    window
}

/// Four weights or samples, one SIMD register of a 128-bit machine.
type Quad = [f32; 4];

/// The sum of `weight(n) * samples[n]` over the quads of the window, for each channel. The even quads and the odd ones add up in
/// a register of their own (two chains instead of one, which the processor works at once); at the end the two are added lane by
/// lane and the four lanes in pairs. (Before T06-076 the eight lanes were added one after the other, which is a chain of seven
/// that the processor cannot take apart: the output differs by the rounding of those few additions.)
#[inline(always)]
fn sum<const C: usize>(weight: impl Fn(usize) -> Quad, planes: [&[f32; TAPS]; C]) -> [f32; C] {
    let mut lanes = [[[0.0f32; 4]; 2]; C];
    for n in 0..TAPS / 4 {
        let w = weight(n);
        for (sums, plane) in lanes.iter_mut().zip(&planes) {
            let s = plane.as_chunks::<4>().0[n];
            for i in 0..4 {
                sums[n % 2][i] += w[i] * s[i];
            }
        }
    }
    lanes.map(|[even, odd]| {
        let both: Quad = std::array::from_fn(|i| even[i] + odd[i]);
        (both[0] + both[2]) + (both[1] + both[3])
    })
}

/// The sums of the window with the weights of one row.
#[inline]
fn filter<const C: usize>(weights: &[f32; TAPS], planes: [&[f32; TAPS]; C]) -> [f32; C] {
    let weights = weights.as_chunks::<4>().0;
    sum(|n| weights[n], planes)
}

/// [`filter`] with the weights a share `mu` of the way from one row to the next.
#[inline]
fn filter_between<const C: usize>(
    (k0, slope): (&[f32; TAPS], &[f32; TAPS]),
    mu: f32,
    planes: [&[f32; TAPS]; C],
) -> [f32; C] {
    let (k0, slope) = (k0.as_chunks::<4>().0, slope.as_chunks::<4>().0);
    sum(
        |n| std::array::from_fn(|i| k0[n][i] + slope[n][i] * mu),
        planes,
    )
}

/// The filter worked out frame by frame the plain way, for the tests to hold the fast read to.
#[cfg(test)]
impl SourceKernel {
    /// The left and right values at `frame + frac` of `samples` (interleaved, 1 or 2 `channels`). The sum of each channel is the
    /// eight lanes of the kernel's taps (lane `i` has the taps `i`, `i + 8`, ...) put together by `together`: `lanes_in_pairs`
    /// is what [`SourceKernel::read`] does bit for bit, `lanes_in_a_row` what the filter did before T06-076.
    pub(crate) fn read_plain(
        &self,
        samples: &[f32],
        channels: usize,
        looped: bool,
        (frame, frac): (usize, f64),
        together: fn([f32; 8]) -> f32,
    ) -> [f32; 2] {
        let frames = samples.len() / channels;
        if frames == 0 {
            return [0.0; 2];
        }
        let x = frac * SOURCE_PHASES as f64;
        let row = (x as usize).min(SOURCE_PHASES - 1);
        let mu = (x - row as f64) as f32;
        let (k0, k1) = (&self.rows[row], &self.rows[row + 1]);
        let mut weights = *k0;
        if mu != 0.0 {
            for ((w, a), b) in weights.iter_mut().zip(k0).zip(k1) {
                *w = a + (b - a) * mu;
            }
        }
        let mut sides = [[0.0f32; TAPS]; 2];
        for j in 0..TAPS {
            let at = frame as i64 + j as i64 + 1 - HALF_TAPS as i64;
            let at = if looped {
                at.rem_euclid(frames as i64)
            } else {
                at
            };
            if (0..frames as i64).contains(&at) {
                for (side, plane) in sides.iter_mut().enumerate() {
                    plane[j] = samples[at as usize * channels + side.min(channels - 1)];
                }
            }
        }
        let dot = |samples: &[f32; TAPS]| {
            let mut lanes = [0.0f32; 8];
            for (tap, (w, s)) in weights.iter().zip(samples).enumerate() {
                lanes[tap % 8] += w * s;
            }
            together(lanes)
        };
        [dot(&sides[0]), dot(&sides[1])]
    }
}

/// The eight lanes put together as [`SourceKernel::read`] does.
#[cfg(test)]
pub(crate) fn lanes_in_pairs(lanes: [f32; 8]) -> f32 {
    let both: Quad = std::array::from_fn(|i| lanes[i] + lanes[i + 4]);
    (both[0] + both[2]) + (both[1] + both[3])
}

/// The eight lanes put together as the filter did until T06-076: one after the other.
#[cfg(test)]
pub(crate) fn lanes_in_a_row(lanes: [f32; 8]) -> f32 {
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

    /// Noise in -1..1 (a worst case for rounding: nothing cancels), frames of `channels`.
    fn noise_frames<const C: usize>(frames: usize) -> Vec<[f32; C]> {
        let mut seed = 0x9e37_79b9_u32;
        (0..frames)
            .map(|_| {
                std::array::from_fn(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as f32 / u32::MAX as f32 * 2.0 - 1.0
                })
            })
            .collect()
    }

    /// T06-076: the filter reads every place of a buffer, near its ends and inside, in a loop and not, as the plain sum does (bit
    /// for bit), and as the sum did before (all but the rounding of the last few additions).
    fn the_source_filter_is_the_plain_sum<const C: usize>() -> f32 {
        let kernel = SourceKernel::new();
        let frames = noise_frames::<C>(1_500);
        let flat: Vec<f32> = frames.iter().flatten().copied().collect();
        let mut worst = 0.0f32;
        for looped in [false, true] {
            // Out of order too, so that the stretch of `Near` is made again and again.
            let mut near = Near::new();
            let places = (0..1_500).step_by(7).chain((0..1_500).rev().step_by(11));
            for frame in places {
                for frac in [0.0, 0.25, 0.5, 0.123_456_7, 0.999_9, 1.0 - 1e-12] {
                    let got = kernel.read(&frames, looped, (frame, frac), &mut near);
                    let at = (frame, frac);
                    let plain = kernel.read_plain(&flat, C, looped, at, lanes_in_pairs);
                    assert_eq!(
                        got.map(f32::to_bits),
                        plain.map(f32::to_bits),
                        "{C} channels, looped {looped}, frame {frame} + {frac}"
                    );
                    let before = kernel.read_plain(&flat, C, looped, at, lanes_in_a_row);
                    for (a, b) in got.iter().zip(&before) {
                        worst = worst.max((a - b).abs());
                    }
                }
            }
        }
        worst
    }

    #[test]
    fn the_source_filter_differs_from_what_it_was_by_less_than_rounding() {
        for worst in [
            the_source_filter_is_the_plain_sum::<1>(),
            the_source_filter_is_the_plain_sum::<2>(),
        ] {
            // Noise at full scale: the sums reach about 1; a difference of 5e-7 is -126 dB (16 bits are -96 dB).
            println!("the largest difference from the old order of the sum: {worst:e}");
            assert!(worst < 5e-7, "{worst}");
        }
    }
}
