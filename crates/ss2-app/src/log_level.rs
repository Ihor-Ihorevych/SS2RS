//! `--log-level LEVEL` (T08-020b): how much a run logs, mostly for a dedicated server that runs for days. The `RUST_LOG` variable,
//! when it is set, still wins.

use std::sync::OnceLock;

/// The words the flag takes.
const LEVELS: [&str; 6] = ["off", "error", "warn", "info", "debug", "trace"];

static LEVEL: OnceLock<&'static str> = OnceLock::new();

/// Takes `--log-level LEVEL` out of `args`, remembers it for [`filter`] and returns what is left.
///
/// # Errors
/// The flag given twice, or without one of `off`, `error`, `warn`, `info`, `debug`, `trace`.
pub(crate) fn extract_args(args: Vec<String>) -> Result<Vec<String>, String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut found: Option<&'static str> = None;
    let mut words = args.into_iter();
    while let Some(word) = words.next() {
        if word != "--log-level" {
            rest.push(word);
            continue;
        }
        let level = words
            .next()
            .and_then(|w| LEVELS.iter().find(|l| l.eq_ignore_ascii_case(&w)).copied())
            .ok_or_else(|| format!("--log-level needs one of {}", LEVELS.join(", ")))?;
        if found.replace(level).is_some() {
            return Err("--log-level was given twice".into());
        }
    }
    if let Some(level) = found {
        let _ = LEVEL.set(level);
    }
    Ok(rest)
}

/// The filter the log starts with: the `--log-level` word, `info` without one.
pub(crate) fn filter() -> &'static str {
    LEVEL.get().copied().unwrap_or("info")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn the_flag_is_taken_out_and_the_rest_is_left_alone() {
        let rest = extract_args(words("--dedicated --log-level DEBUG --data x")).unwrap();
        assert_eq!(rest, words("--dedicated --data x"));
    }

    #[test]
    fn a_missing_wrong_or_repeated_level_is_refused() {
        for bad in [
            "--log-level",
            "--log-level loud",
            "--log-level info --log-level warn",
        ] {
            assert!(extract_args(words(bad)).is_err(), "{bad}");
        }
        assert_eq!(extract_args(words("--data x")).unwrap(), words("--data x"));
    }
}
