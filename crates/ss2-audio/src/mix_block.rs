//! One block of one voice that plays a decoded buffer (T06-074).
//!
//! What sounds is the same loop for all: at each output frame the buffer is read at the voice's place, turned up or down and
//! added to the speakers. What differs is how it is read (a copy, a straight line between two frames, the band-limited filter)
//! and how the gain runs over the block (steady, a ramp, a ramp with a fade-out). Each pair is compiled on its own, so that the
//! common ones (a sound at the mixer's own rate whose gain does not change) cost next to nothing. The samples are the same to
//! the last bit whichever way is taken (`mix_block_tests.rs` holds the plain loop to compare with).

use ss2_audio_api::PlayParams;

use crate::mixer::{Sample, SampleBuffer, Samples};
use crate::resample::{Near, SourceKernel};
use crate::speakers::MAX_GAINS;

/// The gains of a voice: left and right of every pair of speakers.
pub(crate) type Gains = [f32; MAX_GAINS];
/// A fade-out: the frames left of it, and its length.
pub(crate) type Stop = Option<(u64, u64)>;

/// What one block of one voice needs to know.
pub(crate) struct BlockCtx {
    pub(crate) frames: usize,
    pub(crate) mixer_rate: f64,
    pub(crate) mixing: bool,
    pub(crate) from: Gains,
    pub(crate) target: Gains,
    pub(crate) suspend_from: f32,
    pub(crate) suspend_to: f32,
}

impl BlockCtx {
    /// The first `N` gains of output frame `f`: the ramp across the block, the stop's fade and the suspend ramp. Advances the
    /// stop fade.
    #[inline]
    pub(crate) fn gains<const N: usize>(&self, f: usize, stop: &mut Stop) -> [f32; N] {
        let mut fade = 1.0;
        if let Some((left, total)) = stop.as_mut() {
            fade = *left as f32 / *total as f32;
            *left = left.saturating_sub(1);
        }
        self.ramp(f, fade)
    }

    #[inline]
    fn ramp<const N: usize>(&self, f: usize, fade: f32) -> [f32; N] {
        let t = (f + 1) as f32 / self.frames as f32;
        let suspend = self.suspend_from + (self.suspend_to - self.suspend_from) * t;
        std::array::from_fn(|k| {
            (self.from[k] + (self.target[k] - self.from[k]) * t) * fade * suspend
        })
    }

    /// The gains of every frame of a block without a fade-out in which nothing ramps.
    fn steady(&self) -> Option<Gains> {
        (self.from == self.target && self.suspend_from.to_bits() == self.suspend_to.to_bits())
            .then(|| self.from.map(|gain| gain * self.suspend_from))
    }
}

/// How the frames of a buffer are read.
trait Read {
    /// The left and right values at `cursor`, which is inside the buffer.
    fn at(&mut self, cursor: f64) -> [f32; 2];
}

/// A straight line between two neighbouring frames of `C` channels (1 or 2).
struct Linear<'a, S, const C: usize> {
    frames: &'a [[S; C]],
    looped: bool,
}

impl<S: Sample, const C: usize> Read for Linear<'_, S, C> {
    #[inline]
    fn at(&mut self, cursor: f64) -> [f32; 2] {
        let i = cursor as usize;
        let frac = (cursor - i as f64) as f32;
        let a = &self.frames[i];
        // Past the last frame: the first of a loop, else the last goes on.
        let b = match self.frames.get(i + 1) {
            Some(next) => next,
            None if self.looped => &self.frames[0],
            None => a,
        };
        [0, C - 1].map(|side| (a[side].held() * (1.0 - frac) + b[side].held() * frac) * S::SCALE)
    }
}

/// The band-limited read, for a buffer below the mixer's rate.
struct BandLimited<'a, S> {
    kernel: &'a SourceKernel,
    samples: &'a [S],
    channels: usize,
    looped: bool,
    near: &'a mut Near,
}

impl<S: Sample> Read for BandLimited<'_, S> {
    #[inline]
    fn at(&mut self, cursor: f64) -> [f32; 2] {
        let i = cursor as usize;
        let frac = cursor - i as f64;
        (self.kernel).read(
            self.samples,
            self.channels,
            self.looped,
            (i, frac),
            self.near,
        )
    }
}

/// Where a voice is in its buffer and how it goes on.
struct Place<'a> {
    /// The length of the buffer in frames.
    end: usize,
    looped: bool,
    step: f64,
    cursor: &'a mut f64,
}

impl Place<'_> {
    /// Whether there is a frame to read here; a loop past its end goes on at its start.
    #[inline]
    fn inside(&mut self) -> bool {
        if *self.cursor < self.end as f64 {
            return true;
        }
        if self.looped && self.end > 0 {
            // By the length, not once: a loop shorter than the step (a few frames, played fast) is still past
            // its end after one length. (For the usual overshoot below two lengths it is the same number.)
            *self.cursor %= self.end as f64;
            return true;
        }
        false
    }

    /// Give `put` what each of `frames` output frames reads. Returns whether the voice has ended.
    #[inline]
    fn play(
        &mut self,
        read: &mut impl Read,
        frames: usize,
        mut put: impl FnMut(usize, [f32; 2]),
    ) -> bool {
        for f in 0..frames {
            if !self.inside() {
                return true;
            }
            put(f, read.at(*self.cursor));
            *self.cursor += self.step;
        }
        false
    }

    /// [`play`](Self::play) of a voice that stands on a whole frame and goes one on at a time: the frames as they are.
    #[inline]
    fn copy<S: Sample, const C: usize>(
        &mut self,
        source: &[[S; C]],
        frames: usize,
        mut put: impl FnMut(usize, [f32; 2]),
    ) -> bool {
        let mut done = 0;
        while done < frames {
            if !self.inside() {
                return true;
            }
            let from = *self.cursor as usize;
            let run = (frames - done).min(self.end - from);
            for (f, frame) in (done..).zip(&source[from..from + run]) {
                put(f, [frame[0].value(), frame[C - 1].value()]);
            }
            *self.cursor += run as f64;
            done += run;
        }
        false
    }
}

/// Which way to read a buffer.
enum Way<'a, S, const C: usize> {
    Copy(&'a [[S; C]]),
    Line(Linear<'a, S, C>),
    Filter(BandLimited<'a, S>),
}

/// One block of a voice that plays a decoded buffer. Returns whether the voice has ended.
pub(crate) fn mix_buffer(
    buffer: &SampleBuffer,
    kernel: &SourceKernel,
    params: &PlayParams,
    cursor: &mut f64,
    stop: &mut Stop,
    ctx: &BlockCtx,
    sinks: (&mut [f32], &mut [f32]),
) -> bool {
    let voice = (buffer.rate, params);
    match (buffer.channels, &buffer.samples) {
        (1, Samples::Steps(s)) => mix_channels::<_, 1>(s, voice, kernel, cursor, stop, ctx, sinks),
        (2, Samples::Steps(s)) => mix_channels::<_, 2>(s, voice, kernel, cursor, stop, ctx, sinks),
        (1, Samples::Floats(s)) => mix_channels::<_, 1>(s, voice, kernel, cursor, stop, ctx, sinks),
        (2, Samples::Floats(s)) => mix_channels::<_, 2>(s, voice, kernel, cursor, stop, ctx, sinks),
        // `SampleBuffer::new` lets no other through; the mixer drops the voice and says why.
        (n, _) => panic!("a sound of {n} channels"),
    }
}

fn mix_channels<S: Sample, const C: usize>(
    samples: &[S],
    (rate, params): (u32, &PlayParams),
    kernel: &SourceKernel,
    cursor: &mut f64,
    stop: &mut Stop,
    ctx: &BlockCtx,
    (out, around): (&mut [f32], &mut [f32]),
) -> bool {
    let frames = samples.as_chunks::<C>().0;
    let step = f64::from(params.pitch) * f64::from(rate) / ctx.mixer_rate;
    let looped = params.looped;
    // By the rates, not by the step: a change of pitch never switches the filter.
    let mut near = None;
    let mut way = if f64::from(rate) < ctx.mixer_rate {
        Way::Filter(BandLimited {
            kernel,
            samples,
            channels: C,
            looped,
            near: near.insert(Near::new()),
        })
    } else if step == 1.0 && cursor.fract() == 0.0 {
        Way::Copy(frames)
    } else {
        Way::Line(Linear { frames, looped })
    };
    let mut place = Place {
        end: frames.len(),
        looped,
        step,
        cursor,
    };
    let n = ctx.frames;
    if !ctx.mixing {
        for _ in 0..n {
            if !place.inside() {
                return true;
            }
            if let Some((left, _)) = stop.as_mut() {
                *left = left.saturating_sub(1);
            }
            *place.cursor += step;
        }
        return false;
    }
    if !around.is_empty() {
        return way.play(&mut place, n, |f, frame| {
            add_frame(out, around, f, frame, &ctx.gains(f, stop));
        });
    }
    let out = &mut out.as_chunks_mut::<2>().0[..n];
    if stop.is_some() {
        way.play(&mut place, n, |f, frame| {
            add(&mut out[f], frame, ctx.gains(f, stop));
        })
    } else if let Some([left, right, ..]) = ctx.steady() {
        way.play(&mut place, n, |f, frame| {
            add(&mut out[f], frame, [left, right]);
        })
    } else {
        way.play(&mut place, n, |f, frame| {
            add(&mut out[f], frame, ctx.ramp(f, 1.0));
        })
    }
}

impl<S: Sample, const C: usize> Way<'_, S, C> {
    #[inline]
    fn play(
        &mut self,
        place: &mut Place<'_>,
        frames: usize,
        put: impl FnMut(usize, [f32; 2]),
    ) -> bool {
        match self {
            Self::Copy(source) => place.copy(source, frames, put),
            Self::Line(line) => place.play(line, frames, put),
            Self::Filter(filter) => place.play(filter, frames, put),
        }
    }
}

/// Add a frame to the front pair alone.
#[inline]
fn add(out: &mut [f32; 2], [l, r]: [f32; 2], [left, right]: [f32; 2]) {
    out[0] += l * left;
    out[1] += r * right;
}

/// Put frame `f` of a voice into the front pair and, for surround speakers, the others: left to each left one.
pub(crate) fn add_frame(
    out: &mut [f32],
    around: &mut [f32],
    f: usize,
    [l, r]: [f32; 2],
    gains: &Gains,
) {
    out[2 * f] += l * gains[0];
    out[2 * f + 1] += r * gains[1];
    if around.is_empty() {
        return;
    }
    for (pair, block) in around.chunks_exact_mut(out.len()).enumerate() {
        block[2 * f] += l * gains[2 * pair + 2];
        block[2 * f + 1] += r * gains[2 * pair + 3];
    }
}

#[cfg(test)]
#[path = "mix_block_tests.rs"]
mod tests;
