//! The speakers the mixer can play on (T06-023): stereo, 5.1 and 7.1. Our own choice of panning; what the original's sound
//! backends do with more than two speakers is not known.
//!
//! The mixer and the ring work in **pairs** of speakers: front, rear and (7.1) side. The front centre and the low-frequency
//! channel are never fed. A positional voice is panned with constant power between the two speakers next to its direction;
//! a voice that is not placed (2D sounds, music) plays on the front pair exactly as in stereo.

use crate::ring::RingReader;

/// The most pairs a layout has.
pub(crate) const MAX_PAIRS: usize = 3;
/// The most gains a voice has: two per pair.
pub(crate) const MAX_GAINS: usize = 2 * MAX_PAIRS;
/// The most channels of a device frame that are fed; a device's further channels stay silent.
pub(crate) const MAX_CHANNELS: usize = 8;

/// The speaker layout of the output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Speakers {
    /// Two speakers (and every channel count that is not one of the others).
    #[default]
    Stereo,
    /// 5.1: front, centre, low frequency, rear.
    Surround51,
    /// 7.1: 5.1 with side speakers.
    Surround71,
}

/// Where a speaker stands (degrees from straight ahead, clockwise) and its place among a voice's gains.
type Speaker = (f32, usize);
const AROUND_51: [Speaker; 4] = [(-110.0, 2), (-30.0, 0), (30.0, 1), (110.0, 3)];
const AROUND_71: [Speaker; 6] = [
    (-150.0, 2),
    (-90.0, 4),
    (-30.0, 0),
    (30.0, 1),
    (90.0, 5),
    (150.0, 3),
];

impl Speakers {
    /// The layout of a device with `channels` channels.
    pub fn of_channels(channels: u16) -> Self {
        match channels {
            6 => Self::Surround51,
            8 => Self::Surround71,
            _ => Self::Stereo,
        }
    }

    /// The pairs of speakers that are fed.
    pub(crate) fn pairs(self) -> usize {
        match self {
            Self::Stereo => 1,
            Self::Surround51 => 2,
            Self::Surround71 => 3,
        }
    }

    /// The gains (front left and right, rear left and right, side left and right) of a sound in the direction `azimuth`
    /// (radians from straight ahead, positive to the right), of which `level` (0 to 1) is horizontal: a sound overhead or
    /// underfoot has no side to come from and moves to the front. The squares add up to 1. `None` for stereo, which the
    /// mixer pans itself.
    pub(crate) fn around(self, azimuth: f32, level: f32) -> Option<[f32; MAX_GAINS]> {
        let ring: &[Speaker] = match self {
            Self::Stereo => return None,
            Self::Surround51 => &AROUND_51,
            Self::Surround71 => &AROUND_71,
        };
        let angle = azimuth.to_degrees();
        let mut gains = [0.0; MAX_GAINS];
        for (k, &(from, a)) in ring.iter().enumerate() {
            let (to, b) = ring[(k + 1) % ring.len()];
            let width = (to - from).rem_euclid(360.0);
            let past = (angle - from).rem_euclid(360.0);
            if past <= width {
                let turn = past / width * std::f32::consts::FRAC_PI_2;
                gains[a] = turn.cos();
                gains[b] = turn.sin();
                break;
            }
        }
        if level < 1.0 {
            let level = level.max(0.0);
            for g in &mut gains {
                *g *= level;
            }
            // The rest goes to the front, as much to the left as to the right.
            let front = (1.0 - level) * std::f32::consts::FRAC_1_SQRT_2;
            gains[0] += front;
            gains[1] += front;
            let power = gains.iter().map(|g| g * g).sum::<f32>().sqrt();
            for g in &mut gains {
                *g /= power;
            }
        }
        Some(gains)
    }
}

/// Where each gain (front, rear, side pairs) sits in a device frame. WASAPI and CoreAudio: front, centre, low frequency,
/// rear, side. ALSA puts the rear pair before the centre (untried, T06-026).
#[cfg(not(target_os = "linux"))]
const PLACES: [usize; MAX_GAINS] = [0, 1, 4, 5, 6, 7];
#[cfg(target_os = "linux")]
const PLACES: [usize; MAX_GAINS] = [0, 1, 2, 3, 6, 7];

/// Take up to `frames` device frames of a device with `channels` channels from the ring, which holds one stereo frame per fed
/// pair for each of them, and hand each to `each` as the device's channels: one channel gets the mean of left and right,
/// channels that are not fed are silent. Returns how many were read. Allocation-free and wait-free.
pub(crate) fn read_frames(
    reader: &mut RingReader,
    channels: usize,
    frames: usize,
    mut each: impl FnMut([f32; MAX_CHANNELS]),
) -> usize {
    let pairs = Speakers::of_channels(channels as u16).pairs();
    let frames = frames.min(reader.available() / pairs);
    let mut frame = [0.0; MAX_CHANNELS];
    let mut pair = 0;
    reader.read_with(frames * pairs, |l, r| {
        if channels == 1 {
            frame[0] = 0.5 * (l + r);
        } else {
            frame[PLACES[2 * pair]] = l;
            frame[PLACES[2 * pair + 1]] = r;
        }
        pair += 1;
        if pair == pairs {
            pair = 0;
            each(frame);
        }
    });
    frames
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::frame_ring;

    fn gains(speakers: Speakers, degrees: f32) -> [f32; MAX_GAINS] {
        speakers.around(degrees.to_radians(), 1.0).unwrap()
    }

    fn near(a: [f32; MAX_GAINS], b: [f32; MAX_GAINS]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn a_direction_is_shared_by_the_two_speakers_next_to_it_at_constant_power() {
        let h = std::f32::consts::FRAC_1_SQRT_2;
        for speakers in [Speakers::Surround51, Speakers::Surround71] {
            assert!(near(gains(speakers, 0.0), [h, h, 0.0, 0.0, 0.0, 0.0]));
            assert!(near(gains(speakers, 30.0), [0.0, 1.0, 0.0, 0.0, 0.0, 0.0]));
            assert!(near(gains(speakers, 180.0), [0.0, 0.0, h, h, 0.0, 0.0]));
            for degrees in (-180..=180).step_by(5) {
                let power: f32 = gains(speakers, degrees as f32).iter().map(|g| g * g).sum();
                assert!(
                    (power - 1.0).abs() < 1e-5,
                    "{speakers:?} {degrees}: {power}"
                );
            }
        }
        // Right of the listener: between front and rear right in 5.1, the side speaker in 7.1.
        let right = gains(Speakers::Surround51, 90.0);
        assert!(right[1] > 0.0 && right[3] > right[1] && right[0] == 0.0 && right[2] == 0.0);
        assert!(near(
            gains(Speakers::Surround71, -90.0),
            [0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        ));
        // Straight overhead is the front.
        let up = Speakers::Surround51.around(3.0, 0.0).unwrap();
        assert!(near(up, [h, h, 0.0, 0.0, 0.0, 0.0]));
        assert!(Speakers::Stereo.around(1.0, 1.0).is_none());
        assert_eq!(Speakers::of_channels(2), Speakers::Stereo);
        assert_eq!(Speakers::of_channels(4), Speakers::Stereo);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn device_frames_take_the_pairs_into_their_places_and_leave_centre_and_bass_silent() {
        let (mut w, mut r) = frame_ring(16);
        // One 7.1 frame: front, rear, side; and half of the next, which is not read.
        w.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]);
        let mut seen = Vec::new();
        assert_eq!(read_frames(&mut r, 8, 4, |f| seen.push(f)), 1);
        assert_eq!(seen, [[1.0, 2.0, 0.0, 0.0, 3.0, 4.0, 5.0, 6.0]]);
        assert_eq!(r.available(), 1);
    }
}
