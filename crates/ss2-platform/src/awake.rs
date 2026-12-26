//! The screen stays on for somebody who plays without the mouse or the keyboard (T03-113). Windows counts the time since
//! the last key or movement of the mouse and turns the screen off after it (five or ten minutes as it is delivered); a
//! gamepad counts for nothing, and neither does a film somebody watches. So each of those starts that count again.
//!
//! Nothing is held: a game that is paused, left alone or gone lets the screen go dark as every other program does.
//! Android keeps the screen on by a flag of the window (`ss2-android`); elsewhere this does nothing yet.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// How often the system is told: well under the shortest time it can be set to, one minute.
const EVERY: Duration = Duration::from_secs(20);

thread_local! {
    static TOLD: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Somebody plays or watches now, though the system may not see it. Cheap to call every frame.
pub fn somebody_is_here() {
    let now = Instant::now();
    if due(TOLD.get(), now) {
        TOLD.set(Some(now));
        #[cfg(windows)]
        if !win32::restart_idle_count() {
            tracing::debug!("the system did not take the word that somebody plays");
        }
    }
}

/// Whether the system has to be told again, `told` being the last time.
fn due(told: Option<Instant>, now: Instant) -> bool {
    told.is_none_or(|at| now.saturating_duration_since(at) >= EVERY)
}

/// This file's `unsafe` (`docs/CODING_STANDARDS.md`): one call that takes a number and gives one back.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win32 {
    use windows_sys::Win32::System::Power::{
        ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };

    /// Start the counts after which the screen goes off and the PC sleeps again. Without `ES_CONTINUOUS`, so that nothing
    /// stays asked for. `false` when the system refused.
    pub(super) fn restart_idle_count() -> bool {
        // SAFETY: the function takes flags by value and touches no memory of ours; any combination of flags is allowed.
        unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) != 0 }
    }

    #[cfg(test)]
    mod tests {
        use windows_sys::Win32::System::Power::ES_CONTINUOUS;

        use super::*;

        /// The state the call before left is what the next one gives back: only "nothing is held".
        #[test]
        fn the_system_takes_it_and_nothing_stays_asked_for() {
            assert!(restart_idle_count());
            // SAFETY: as above.
            let before = unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            assert_eq!(before & (ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_is_told_at_once_and_then_every_twenty_seconds() {
        let start = Instant::now();
        assert!(due(None, start));
        assert!(!due(Some(start), start));
        assert!(!due(Some(start), start + EVERY - Duration::from_millis(1)));
        assert!(due(Some(start), start + EVERY));
        // A clock that went back (it should not) is no reason to ask every frame.
        assert!(!due(Some(start + EVERY), start));
    }
}
