//! Scheduling priority of the audio threads (T03-090).
//!
//! On a phone the mixer thread competes with the loader and render threads for the same few cores and runs at the default priority,
//! so a busy moment (the level loading, the first frames of a level) kept it away for longer than the mix-ahead lasted, and the
//! device ran dry. Android's own audio code runs its threads at a "nice" value of -16; an app may lower its own threads' value to
//! that, so the mixer asks for it. Elsewhere this does nothing (the desktop sound APIs boost their own callback thread).

/// How urgent a thread's work is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThreadRole {
    /// The thread that renders the mix ahead of the device: it must run every few milliseconds.
    Mixer,
    /// The thread that decodes music a packet at a time: it has half a second of slack, but must not starve.
    Decoder,
}

impl ThreadRole {
    /// The nice value to ask for on Android (lower is more urgent): `THREAD_PRIORITY_AUDIO` and `THREAD_PRIORITY_DISPLAY`.
    #[cfg(any(target_os = "android", test))]
    pub(crate) fn android_nice(self) -> i32 {
        match self {
            Self::Mixer => -16,
            Self::Decoder => -8,
        }
    }
}

/// Raise the calling thread to the priority of its `role`; failure is logged once at debug level and ignored.
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
pub(crate) fn raise(role: ThreadRole) {
    let nice = role.android_nice();
    // SAFETY: `gettid` and `setpriority` take and return plain integers and touch no memory of ours; `PRIO_PROCESS` with a
    // thread id addresses that one thread on Linux.
    let result = unsafe {
        let tid = libc::gettid();
        libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, nice)
    };
    if result == 0 {
        tracing::info!("audio: {role:?} thread priority set to nice {nice}");
    } else {
        tracing::warn!(
            "audio: could not raise the {role:?} thread to nice {nice}: {}",
            std::io::Error::last_os_error()
        );
    }
}

/// Not Android: nothing to do.
#[cfg(not(target_os = "android"))]
pub(crate) fn raise(_role: ThreadRole) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mixer_is_more_urgent_than_the_decoder_and_both_are_above_normal() {
        assert!(ThreadRole::Mixer.android_nice() < ThreadRole::Decoder.android_nice());
        assert!(ThreadRole::Decoder.android_nice() < 0);
    }

    #[test]
    fn raising_a_thread_never_panics_here() {
        raise(ThreadRole::Mixer);
        raise(ThreadRole::Decoder);
    }
}
