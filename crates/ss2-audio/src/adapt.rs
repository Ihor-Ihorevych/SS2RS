//! How the engine's mix-ahead and device buffer answer a device that runs dry, and how they come back (T06-091), as pure rules over
//! plain numbers (the engine hands in the seconds that have passed), so that they can be tested without a clock or a device.
//!
//! An underrun lengthens the mix-ahead by one step. That alone only ever grows it: a phone's level load, which starves the mixer thread
//! for a while, would leave every shot 0.3 s late for the rest of the session. So
//!
//! * an underrun while the sound is held (a loading screen, a pause) or in the first second after it comes back is not a sign that the
//!   machine cannot keep up, and **does not count**;
//! * the mix-ahead gives a step back after every 30 s without an underrun, down to what the device needs at the least;
//! * a device buffer that grew because the system called for audio too late shrinks by half after 5 minutes without a late call, and
//!   only while the sound is held (the device is opened again for it, which nobody hears then).

/// The step the mix-ahead grows and shrinks by, in milliseconds.
pub(crate) const STEP_MS: f32 = 10.0;
/// Seconds without an underrun after which the mix-ahead gives a step back (and again after as many more).
pub(crate) const GIVE_BACK_AFTER_S: f64 = 30.0;
/// Seconds after a device was opened in which its underruns do not count (it is starting up).
pub(crate) const SETTLE_S: f64 = 0.5;
/// The least time between two steps up, in seconds: a burst of underruns is one step.
pub(crate) const BURST_S: f64 = 0.5;
/// Seconds after the sound came back in which underruns do not count.
pub(crate) const RESUME_GRACE_S: f64 = 1.0;
/// Seconds without a late call after which a device buffer that grew is made smaller again.
pub(crate) const BUFFER_GIVE_BACK_AFTER_S: f64 = 300.0;

/// The pause before the engine looks again for the output device the player chose, which is not what plays, in seconds: 4 s, doubled
/// for every time it was there and still could not be opened, to 4 minutes at the most.
pub(crate) fn probe_pause(failed: u32) -> std::time::Duration {
    std::time::Duration::from_secs(4u64 << failed.min(6))
}

/// What the clock says about the output, as far as the rules need it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    /// Seconds since the device was opened.
    pub since_open_s: f64,
    /// Whether the sound is held now (the engine was told to suspend it).
    pub held: bool,
    /// Seconds since the sound came back from a hold, `None` if it has not been held (or is held now).
    pub since_resume_s: Option<f64>,
}

impl Moment {
    /// Whether what happens now is a sign of the machine's load and not of the start-up of a device or a hold of the sound.
    pub(crate) fn counts(&self) -> bool {
        self.since_open_s > SETTLE_S
            && !self.held
            && self.since_resume_s.is_none_or(|s| s > RESUME_GRACE_S)
    }
}

/// The mix-ahead after an underrun that counts, `since_step_s` seconds after the last step up: one step more (not above `cap`), unless
/// that last step is too near (a burst of underruns is one).
pub(crate) fn after_underrun(ms: f32, cap: f32, since_step_s: f64) -> f32 {
    if since_step_s > BURST_S {
        (ms + STEP_MS).min(cap)
    } else {
        ms
    }
}

/// The mix-ahead after `quiet_s` seconds without an underrun: a step less (not below `floor`) once the time is up. The caller starts
/// counting again from zero whenever this is not the same number.
pub(crate) fn after_quiet(ms: f32, floor: f32, quiet_s: f64) -> f32 {
    if quiet_s >= GIVE_BACK_AFTER_S && ms > floor {
        (ms - STEP_MS).max(floor)
    } else {
        ms
    }
}

/// The device buffer to open again with, when the sound is held and `quiet_s` seconds have passed without a late call: half of the
/// one that grew, but not below `base` (the one asked for first). `None` when it stays.
pub(crate) fn smaller_buffer(current: u32, base: u32, quiet_s: f64, held: bool) -> Option<u32> {
    (held && current > base && quiet_s >= BUFFER_GIVE_BACK_AFTER_S).then(|| (current / 2).max(base))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(since_open_s: f64, held: bool, since_resume_s: Option<f64>) -> Moment {
        Moment {
            since_open_s,
            held,
            since_resume_s,
        }
    }

    #[test]
    fn the_look_for_the_chosen_device_slows_down_when_it_does_not_open() {
        let secs = |n| probe_pause(n).as_secs();
        assert_eq!((secs(0), secs(1), secs(2)), (4, 8, 16));
        assert_eq!(secs(6), 256);
        assert_eq!(secs(60), 256, "and no further");
    }

    #[test]
    fn an_underrun_counts_only_when_the_device_is_settled_and_the_sound_is_not_held() {
        assert!(moment(10.0, false, None).counts());
        assert!(!moment(0.2, false, None).counts(), "a device starting up");
        assert!(!moment(10.0, true, None).counts(), "a loading screen");
        assert!(
            !moment(10.0, false, Some(0.3)).counts(),
            "just after the sound came back"
        );
        assert!(moment(10.0, false, Some(1.5)).counts(), "a while after");
    }

    #[test]
    fn a_burst_of_underruns_is_one_step_up_to_the_cap() {
        assert_eq!(after_underrun(40.0, 200.0, 5.0), 50.0);
        assert_eq!(after_underrun(50.0, 200.0, 0.1), 50.0, "too soon after one");
        assert_eq!(after_underrun(195.0, 200.0, 5.0), 200.0);
        assert_eq!(after_underrun(200.0, 200.0, 5.0), 200.0, "capped");
    }

    #[test]
    fn the_mix_ahead_gives_a_step_back_for_every_half_minute_without_an_underrun() {
        assert_eq!(after_quiet(200.0, 40.0, 29.0), 200.0, "not yet");
        assert_eq!(after_quiet(200.0, 40.0, 30.0), 190.0);
        assert_eq!(after_quiet(44.0, 40.0, 60.0), 40.0, "not below the floor");
        assert_eq!(after_quiet(40.0, 40.0, 600.0), 40.0, "already there");
        // From the cap of a phone back to its start takes a number of steps and not one jump.
        let (mut ms, mut steps) = (400.0, 0);
        while ms > 120.0 {
            ms = after_quiet(ms, 120.0, GIVE_BACK_AFTER_S);
            steps += 1;
        }
        assert_eq!(steps, 28);
    }

    #[test]
    fn up_and_down_do_not_chase_each_other() {
        // A machine that runs dry every 20 s never sees the quiet half minute, so its mix-ahead does not shrink.
        let mut ms = 40.0;
        let mut quiet = 0.0;
        for _ in 0..50 {
            quiet += 20.0;
            ms = after_quiet(ms, 40.0, quiet);
            ms = after_underrun(ms, 200.0, 20.0);
            quiet = 0.0;
        }
        assert_eq!(ms, 200.0);
    }

    #[test]
    fn a_grown_device_buffer_shrinks_only_when_quiet_for_long_and_the_sound_is_held() {
        assert_eq!(smaller_buffer(2048, 512, 301.0, true), Some(1024));
        assert_eq!(smaller_buffer(1024, 512, 301.0, true), Some(512));
        assert_eq!(smaller_buffer(2048, 512, 301.0, false), None, "audible");
        assert_eq!(
            smaller_buffer(2048, 512, 100.0, true),
            None,
            "not quiet yet"
        );
        assert_eq!(smaller_buffer(512, 512, 9_999.0, true), None, "the base");
        assert_eq!(
            smaller_buffer(700, 512, 301.0, true),
            Some(512),
            "not below the base"
        );
    }
}
