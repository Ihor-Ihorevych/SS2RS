//! wgpu error scopes for the start-up and the level load (T04-001b).
//!
//! Without a scope wgpu reports an out-of-memory or validation error to the device's uncaptured-error handler, whose
//! default is to panic with the driver's text. [`Scopes`] catches both kinds around a piece of work instead, so that
//! the log says what the game was doing, what went wrong and what to do about it, and the game goes on (what failed
//! is drawn as nothing, as a refused upload is). [`Renderer::checked`](crate::Renderer::checked) wraps any work in
//! them; the renderer's own start-up is wrapped too. What fails later, while a windowed game draws, goes to
//! [`go_on_after_errors`].

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::gpu::LostSignal;

/// The two error scopes of one stretch of work. Dropping it without [`Scopes::end`] drops the errors.
pub(crate) struct Scopes {
    memory: wgpu::ErrorScopeGuard,
    validation: wgpu::ErrorScopeGuard,
}

/// Start catching out-of-memory and validation errors of `device`.
pub(crate) fn begin(device: &wgpu::Device) -> Scopes {
    Scopes {
        memory: device.push_error_scope(wgpu::ErrorFilter::OutOfMemory),
        validation: device.push_error_scope(wgpu::ErrorFilter::Validation),
    }
}

impl Scopes {
    /// Stop catching and log what was caught while `what` (a phrase like "loading the level"), one line each. Returns
    /// the lines. Waits for the answer: on the native backends it is ready at once.
    pub(crate) fn end(self, what: &str) -> Vec<String> {
        // Last in, first out.
        let validation = pollster::block_on(self.validation.pop());
        let memory = pollster::block_on(self.memory.pop());
        let lines: Vec<String> = [validation, memory]
            .iter()
            .flatten()
            .map(|e| describe(what, e))
            .collect();
        for line in &lines {
            tracing::error!("{line}");
        }
        lines
    }
}

/// How long errors may go on without a pause before the game stops: a picture that never comes back is a crash that does
/// not say so.
const GIVE_UP_AFTER: Duration = Duration::from_secs(10);

/// Errors this far apart are not one run of errors.
const PAUSE: Duration = Duration::from_secs(1);

/// How many different errors are logged; the rest are counted.
const LOGGED: usize = 20;

/// The errors of a game under way, for [`go_on_after_errors`].
#[derive(Debug, Default)]
struct Faults {
    /// Each different line that was logged.
    lines: Vec<String>,
    /// When the present run of errors began, and its last one.
    run: Option<(Instant, Instant)>,
}

/// What to do about an error.
#[derive(Debug, PartialEq, Eq)]
enum Reaction {
    /// Log it and go on.
    Log,
    /// Go on; it is known, or too many others are.
    Ignore,
    /// Stop trusting the device: every picture for [`GIVE_UP_AFTER`] had one.
    GiveUp,
}

impl Faults {
    fn error(&mut self, line: &str, now: Instant) -> Reaction {
        let began = match self.run {
            Some((began, last)) if now.duration_since(last) < PAUSE => began,
            _ => now,
        };
        self.run = Some((began, now));
        if now.duration_since(began) >= GIVE_UP_AFTER {
            return Reaction::GiveUp;
        }
        if self.lines.len() >= LOGGED || self.lines.iter().any(|l| l == line) {
            return Reaction::Ignore;
        }
        self.lines.push(line.to_owned());
        Reaction::Log
    }
}

/// Let a game go on after an error of `device` outside any [`Scopes`]: the picture it happened in is not drawn, the log
/// says why (each different error once), and the next picture is tried. wgpu's own handler ends the program at the
/// first one, though most last only as long as the player looks at what caused them. Errors that go on without a pause for
/// [`GIVE_UP_AFTER`] mean a device that does not work, however it came to that (a driver that was reset under it, a card that is
/// full): the device is reported lost through `lost`, so that the renderer makes a new one, and ends with an error the
/// app can answer (save, say it, leave) when the new one fails as well. The callback used to panic here, in the middle of
/// the frame, which left a crash report and a message about an error in the program, and no save.
pub(crate) fn go_on_after_errors(device: &wgpu::Device, lost: &LostSignal) {
    let faults = Mutex::new(Faults::default());
    let lost = lost.clone();
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        on_error(&faults, &lost, &error, Instant::now());
    }));
}

/// What [`go_on_after_errors`] does for one `error` at `now`.
fn on_error(faults: &Mutex<Faults>, lost: &LostSignal, error: &wgpu::Error, now: Instant) {
    let line = describe("drawing", error);
    let reaction = faults
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .error(&line, now);
    match reaction {
        Reaction::Log => tracing::error!("{line}"),
        Reaction::Ignore => {}
        Reaction::GiveUp => {
            tracing::error!("nothing could be drawn for some time: {line}");
            lost.set(format!("nothing could be drawn for some time: {line}"));
        }
    }
}

/// The log line for `error`, which happened while `what`.
pub(crate) fn describe(what: &str, error: &wgpu::Error) -> String {
    match error {
        wgpu::Error::OutOfMemory { .. } => format!(
            "the graphics card ran out of memory while {what}: close other programs or lower the texture detail on the options screen; what did not fit is not drawn"
        ),
        wgpu::Error::Validation { description, .. } => format!(
            "the graphics driver refused something while {what}: {}. This is a fault of the game or of its data, not of your computer: please report it with this log; what was refused is not drawn",
            description.trim()
        ),
        wgpu::Error::Internal { description, .. } => format!(
            "the graphics driver failed while {what}: {}",
            description.trim()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> wgpu::ErrorSource {
        Box::new(std::io::Error::other("source"))
    }

    #[test]
    fn an_error_is_logged_once_and_only_a_long_run_of_errors_ends_the_game() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut faults = Faults::default();
        assert_eq!(faults.error("a", at(0)), Reaction::Log);
        assert_eq!(faults.error("a", at(16)), Reaction::Ignore);
        assert_eq!(faults.error("b", at(32)), Reaction::Log);
        // A picture with an error now and then, for a minute.
        for i in 1..30 {
            assert_eq!(faults.error("a", at(i * 2000)), Reaction::Ignore);
        }
        // Every picture for ten seconds.
        for ms in (100_000..110_000).step_by(100) {
            assert_eq!(faults.error("a", at(ms)), Reaction::Ignore, "{ms}");
        }
        assert_eq!(faults.error("a", at(110_000)), Reaction::GiveUp);
        // Many different ones do not fill the log.
        let logged = (0..100)
            .filter(|i| faults.error(&i.to_string(), at(200_000 + i * 2000)) == Reaction::Log)
            .count();
        assert_eq!(logged, LOGGED - 2);
    }

    #[test]
    fn a_device_that_fails_every_picture_is_reported_lost_and_does_not_panic() {
        let faults = Mutex::new(Faults::default());
        let lost = LostSignal::new();
        let error = wgpu::Error::Internal {
            source: source(),
            description: "device removed".into(),
        };
        let start = Instant::now();
        // A picture with an error now and then is only logged.
        for i in 0..20 {
            on_error(&faults, &lost, &error, start + Duration::from_secs(i * 2));
        }
        assert!(!lost.is_set(), "now and then is not a lost device");
        // Every picture for eleven seconds.
        for ms in (100_000..111_000).step_by(100) {
            on_error(&faults, &lost, &error, start + Duration::from_millis(ms));
        }
        let reason = lost.take().expect("the device is taken for lost");
        assert!(reason.contains("device removed"), "{reason}");
    }

    #[test]
    fn each_kind_of_error_says_what_was_going_on_and_what_to_do() {
        let memory = describe(
            "loading the level",
            &wgpu::Error::OutOfMemory { source: source() },
        );
        assert!(memory.contains("ran out of memory while loading the level"));
        assert!(memory.contains("texture detail"));
        let validation = describe(
            "starting the renderer",
            &wgpu::Error::Validation {
                source: source(),
                description: "  Texture sample count 3 is invalid\n".into(),
            },
        );
        assert!(
            validation.contains("while starting the renderer: Texture sample count 3 is invalid.")
        );
        assert!(validation.contains("report it"));
        let internal = describe(
            "loading the level",
            &wgpu::Error::Internal {
                source: source(),
                description: "x".into(),
            },
        );
        assert!(internal.contains("failed while loading the level: x"));
    }
}
