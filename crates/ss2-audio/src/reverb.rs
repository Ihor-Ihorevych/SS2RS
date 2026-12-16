//! Environment reverb (roadmap T09-426, a first slice of T06-007): the presets a level's `CEnvSFXEntity` boxes name, and a small Schroeder
//! reverb (four damped comb filters and two all-pass filters per ear) that the mixer feeds with the effects and speech buses while the
//! listener is in such a box.
//!
//! The original hands the preset number (`SfxEnvironment`) to the sound driver, which applies a hardware EAX preset; the presets' own numbers
//! and names are in the game's type table, their settings are the driver's. These are our own stand-ins in the spirit of the classic EAX
//! environments: a decay time, how much of the effects is sent to the reverb, and how dark the tail is.
//!
//! The delay lengths are fixed, so a change of preset moves only the feedback, the damping and the send level (all smoothed by the mixer):
//! nothing clicks.

/// What a preset does to the sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbParams {
    /// Seconds for the tail to fall by 60 dB.
    pub decay_s: f32,
    /// How much of the effects is sent to the reverb (the tail's level against the dry sound), 0 to 1.
    pub send: f32,
    /// How fast the tail darkens, 0 (bright) to 1 (very dark).
    pub damping: f32,
}

/// The `SfxEnvironment` values as the original names them, in order of value.
pub const ENVIRONMENT_NAMES: [&str; 20] = [
    "padded cell",
    "generic",
    "living room",
    "stone room",
    "auditorium",
    "hallway",
    "arena",
    "stone hall",
    "quarry",
    "mountains",
    "plain",
    "cave",
    "sewer pipe",
    "hangar",
    "forest",
    "concert hall",
    "underwater",
    "bathroom",
    "city",
    "parking lot",
];

/// The reverb for an `SfxEnvironment` value; `None` for 0 (the original passes it for "no environment": the listener is in no box), and for
/// a value the game does not define.
#[must_use]
pub fn reverb_for_environment(environment: u8) -> Option<ReverbParams> {
    let (decay_s, send, damping) = match environment {
        // 0: padded cell, also what the original uses for "none".
        1 => (1.5, 0.22, 0.35),  // generic
        2 => (0.6, 0.15, 0.55),  // living room
        3 => (2.3, 0.30, 0.30),  // stone room
        4 => (4.3, 0.34, 0.40),  // auditorium
        5 => (1.6, 0.26, 0.30),  // hallway
        6 => (7.0, 0.36, 0.45),  // arena
        7 => (3.9, 0.34, 0.30),  // stone hall
        8 => (1.5, 0.16, 0.50),  // quarry
        9 => (1.8, 0.12, 0.55),  // mountains
        10 => (1.5, 0.08, 0.60), // plain
        11 => (2.9, 0.36, 0.40), // cave
        12 => (2.8, 0.34, 0.25), // sewer pipe
        13 => (8.0, 0.40, 0.35), // hangar
        14 => (1.5, 0.12, 0.60), // forest
        15 => (3.7, 0.32, 0.40), // concert hall
        16 => (1.5, 0.35, 0.95), // underwater
        17 => (1.5, 0.34, 0.10), // bathroom
        18 => (1.7, 0.16, 0.45), // city
        19 => (1.7, 0.26, 0.30), // parking lot
        _ => return None,
    };
    Some(ReverbParams {
        decay_s,
        send,
        damping,
    })
}

/// Comb delays in frames at 44.1 kHz (the classic Freeverb tunings, left ear; the right ear's are 23 frames longer).
const COMB_TUNING: [usize; 4] = [1116, 1188, 1277, 1356];
/// All-pass delays at 44.1 kHz.
const ALLPASS_TUNING: [usize; 2] = [556, 441];
const STEREO_SPREAD: usize = 23;
const ALLPASS_FEEDBACK: f32 = 0.5;
/// What the sum of the combs is scaled by: four filters, and room for their gain at the loop's resonance.
const INPUT_GAIN: f32 = 0.1;
/// How long, in seconds, the filters keep running after the input has gone quiet, so the tail dies away instead of being cut.
const RINGDOWN_S: f32 = 10.0;

struct Comb {
    line: Vec<f32>,
    at: usize,
    damped: f32,
}

impl Comb {
    fn new(frames: usize) -> Self {
        Self {
            line: vec![0.0; frames.max(1)],
            at: 0,
            damped: 0.0,
        }
    }

    fn run(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        let out = self.line[self.at];
        self.damped = out * (1.0 - damping) + self.damped * damping;
        self.line[self.at] = input + self.damped * feedback;
        self.at = (self.at + 1) % self.line.len();
        out
    }
}

struct Allpass {
    line: Vec<f32>,
    at: usize,
}

impl Allpass {
    fn new(frames: usize) -> Self {
        Self {
            line: vec![0.0; frames.max(1)],
            at: 0,
        }
    }

    fn run(&mut self, input: f32) -> f32 {
        let held = self.line[self.at];
        self.line[self.at] = input + held * ALLPASS_FEEDBACK;
        self.at = (self.at + 1) % self.line.len();
        held - input
    }
}

/// One ear's filters.
struct Ear {
    combs: Vec<Comb>,
    allpasses: Vec<Allpass>,
}

impl Ear {
    fn new(rate: u32, extra: usize) -> Self {
        let scale = |frames: usize| (frames + extra) * rate as usize / 44_100;
        Self {
            combs: COMB_TUNING.iter().map(|&f| Comb::new(scale(f))).collect(),
            allpasses: ALLPASS_TUNING
                .iter()
                .map(|&f| Allpass::new(scale(f)))
                .collect(),
        }
    }

    fn run(&mut self, input: f32, params: &ReverbParams, rate: u32) -> f32 {
        let mut sum = 0.0;
        for comb in &mut self.combs {
            // The loop gain that makes the tail fall 60 dB in `decay_s`.
            let seconds = comb.line.len() as f32 / rate as f32;
            let feedback = 10f32
                .powf(-3.0 * seconds / params.decay_s.max(0.05))
                .min(0.985);
            sum += comb.run(input, feedback, params.damping.clamp(0.0, 0.98));
        }
        let mut wet = sum;
        for allpass in &mut self.allpasses {
            wet = allpass.run(wet);
        }
        wet
    }

    fn clear(&mut self) {
        for comb in &mut self.combs {
            comb.line.fill(0.0);
            comb.damped = 0.0;
        }
        for allpass in &mut self.allpasses {
            allpass.line.fill(0.0);
        }
    }
}

/// The reverb: a stereo send in, a stereo tail out.
pub struct Reverb {
    rate: u32,
    ears: [Ear; 2],
    /// Frames since the send last carried a sound.
    quiet_frames: u64,
}

impl Reverb {
    /// A reverb for output at `rate` frames per second.
    #[must_use]
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            ears: [Ear::new(rate, 0), Ear::new(rate, STEREO_SPREAD)],
            quiet_frames: u64::MAX / 2,
        }
    }

    /// Whether the filters still hold a tail worth running.
    #[must_use]
    pub fn ringing(&self) -> bool {
        (self.quiet_frames as f32) < RINGDOWN_S * self.rate as f32
    }

    /// Add the tail of `send` (interleaved stereo) to `out`, with the send level going from `level_from` to `level_to` across the block and
    /// the other settings from `params`.
    pub fn process(
        &mut self,
        send: &[f32],
        out: &mut [f32],
        params: &ReverbParams,
        level_from: f32,
        level_to: f32,
    ) {
        let frames = send.len().min(out.len()) / 2;
        if frames == 0 {
            return;
        }
        // A send at level 0 feeds nothing in: sounds played where there is no environment leave no tail.
        let fed = level_from > 0.0 || level_to > 0.0;
        if fed && send.iter().any(|s| s.abs() > 1e-6) {
            self.quiet_frames = 0;
        } else {
            self.quiet_frames = self.quiet_frames.saturating_add(frames as u64);
            if !self.ringing() {
                self.clear();
                return;
            }
        }
        for f in 0..frames {
            let t = (f + 1) as f32 / frames as f32;
            let level = level_from + (level_to - level_from) * t;
            let input = (send[2 * f] + send[2 * f + 1]) * INPUT_GAIN;
            for (ear, slot) in self.ears.iter_mut().zip(0..2) {
                out[2 * f + slot] += ear.run(input, params, self.rate) * level;
            }
        }
    }

    fn clear(&mut self) {
        for ear in &mut self.ears {
            ear.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tail_energy(params: &ReverbParams, seconds: f32) -> f32 {
        let rate = 48_000u32;
        let mut reverb = Reverb::new(rate);
        let frames = (seconds * rate as f32) as usize;
        let mut send = vec![0.0f32; 2 * frames];
        send[0] = 1.0;
        send[1] = 1.0;
        let mut out = vec![0.0f32; 2 * frames];
        reverb.process(&send, &mut out, params, 1.0, 1.0);
        out.iter().map(|s| s * s).sum()
    }

    #[test]
    fn every_defined_preset_but_the_none_has_a_reverb() {
        assert!(reverb_for_environment(0).is_none());
        for preset in 1..20 {
            let p = reverb_for_environment(preset).expect("a preset");
            assert!(p.decay_s > 0.0 && (0.0..=1.0).contains(&p.send) && p.damping < 1.0);
        }
        assert!(reverb_for_environment(20).is_none());
        assert_eq!(ENVIRONMENT_NAMES[13], "hangar");
    }

    #[test]
    fn an_impulse_leaves_a_finite_tail_that_dies_away() {
        let p = reverb_for_environment(11).unwrap();
        let early = tail_energy(&p, 0.5);
        assert!(early > 0.0 && early.is_finite());
        // The second half-second holds a smaller share than the first.
        let both = tail_energy(&p, 1.0);
        assert!(both - early < early, "{early} then {}", both - early);
    }

    #[test]
    fn a_longer_decay_keeps_more_of_the_tail() {
        let short = ReverbParams {
            decay_s: 0.4,
            send: 0.3,
            damping: 0.3,
        };
        let long = ReverbParams {
            decay_s: 6.0,
            ..short
        };
        let (l, s) = (tail_energy(&long, 3.0), tail_energy(&short, 3.0));
        assert!(l > 2.0 * s, "{l} {s}");
    }

    #[test]
    fn a_silent_send_adds_nothing_and_stops_ringing() {
        let p = reverb_for_environment(1).unwrap();
        let mut reverb = Reverb::new(48_000);
        assert!(!reverb.ringing());
        let mut out = vec![0.0f32; 960];
        reverb.process(&vec![0.0; 960], &mut out, &p, 1.0, 1.0);
        assert!(out.iter().all(|s| *s == 0.0) && !reverb.ringing());
        let mut send = vec![0.0f32; 960];
        send[0] = 0.5;
        reverb.process(&send, &mut out, &p, 1.0, 1.0);
        assert!(reverb.ringing());
    }
}
