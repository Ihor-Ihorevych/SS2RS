//! wgpu error scopes for the start-up and the level load (T04-001b).
//!
//! Without a scope wgpu reports an out-of-memory or validation error to the device's uncaptured-error handler, whose
//! default is to panic with the driver's text. [`Scopes`] catches both kinds around a piece of work instead, so that
//! the log says what the game was doing, what went wrong and what to do about it, and the game goes on (what failed
//! is drawn as nothing, as a refused upload is). [`Renderer::checked`](crate::Renderer::checked) wraps any work in
//! them; the renderer's own start-up is wrapped too.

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
