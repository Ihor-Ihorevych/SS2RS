//! The launch options of `ss2-app` (T03-020). The app takes its co-op options and developer modes (`--host`, `--screenshot`)
//! out before. (`ss2-server` hands what it is given to `ss2-app`, T08-131.)
//!
//! ```text
//! ss2-app [--connect HOST[:PORT]] [--level NAME] [--data DIR] [--mod NAME[,NAME]...] [--portable] [--set KEY=VALUE]...
//! ```
//!
//! Options are `--name value` or `--name=value`; `--help`/`-h` and `--version`/`-V` stop parsing
//! and are reported as [`Parsed::Help`] and [`Parsed::Version`].

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::{Error, Result};

/// What the command line says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    /// `--data DIR`: the folder with the user's own Serious Sam 2 install.
    pub data_dir: Option<PathBuf>,
    /// `--mod NAME[,NAME]...` (T13-001b): the mods to start with, first loaded first (a later one wins), by the
    /// names of their `.mod` files with or without the ending. `Some` with no name (`--mod none`) is the plain game and
    /// beats the saved choice and the install's own; `None` leaves the choice to those.
    pub mods: Option<Vec<String>>,
    /// `--level NAME`: start directly in this level.
    pub level: Option<String>,
    /// `--connect HOST[:PORT]`: join a server.
    pub connect: Option<String>,
    /// `--listen`: an earlier word for hosting, which the app answers with the one that works (`--host`).
    pub listen: bool,
    /// `--portable`: keep all files next to the executable.
    pub portable: bool,
    /// `--set KEY=VALUE` (repeatable, in order): overrides for settings, applied with
    /// [`Settings::apply_overrides`](crate::settings::Settings::apply_overrides).
    pub set: Vec<String>,
}

/// The outcome of parsing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
    /// Run with these options.
    Run(Box<LaunchOptions>),
    /// Print the usage text and exit successfully.
    Help,
    /// Print the version and exit successfully.
    Version,
}

fn invalid(detail: impl Into<String>) -> Error {
    Error::invalid("command line", detail)
}

/// The usage text for `program` (for `--help` and for error messages).
pub fn usage(program: &str) -> String {
    format!(
        "usage: {program} [--connect HOST[:PORT]] [--level NAME] [--data DIR] [--mod NAME[,NAME]...] [--portable] [--set KEY=VALUE]...\n\n  \
         --connect HOST[:PORT]  join a server (IPv6 in brackets: [::1]:27960)\n  \
         --mod NAME[,NAME]...   start with these mods (`none`: the plain game); beats the saved choice\n  \
         --level NAME           start directly in this level\n  \
         --data DIR             folder with your own Serious Sam 2 install\n  \
         --portable             keep all files next to the executable\n  \
         --set KEY=VALUE        override a setting or a rule of the game (repeatable), e.g. --set difficulty=hard\n  \
         -h, --help             show this text\n  \
         -V, --version          show the version\n"
    )
}

/// Parse the arguments after the program name.
///
/// # Errors
/// [`Error::Invalid`] naming the offending option: an unknown argument, a missing, empty or
/// malformed value, an option given twice, or `--connect` together with `--listen`.
pub fn parse_launch_options<I: IntoIterator<Item = String>>(args: I) -> Result<Parsed> {
    let mut options = LaunchOptions::default();
    let mut seen: BTreeSet<&'static str> = BTreeSet::new();
    let mut args = args.into_iter().peekable();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--version" | "-V" => return Ok(Parsed::Version),
            _ => {}
        }
        let (name, attached) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        let flag: &'static str = match name {
            "--portable" => "--portable",
            "--listen" => "--listen",
            "--data" => "--data",
            "--mod" => "--mod",
            "--level" => "--level",
            "--connect" => "--connect",
            "--set" => "--set",
            _ => return Err(unknown(&arg)),
        };
        // `--set` may be repeated; every other option may be given once.
        if flag != "--set" && !seen.insert(flag) {
            return Err(invalid(format!("{flag} was given twice")));
        }
        if matches!(flag, "--portable" | "--listen") {
            if attached.is_some() {
                return Err(invalid(format!("{flag} takes no value")));
            }
            if flag == "--portable" {
                options.portable = true;
            } else {
                options.listen = true;
            }
            continue;
        }
        let value = match attached {
            Some(value) => value,
            None => match args.next_if(|next| !next.starts_with("--")) {
                Some(value) => value,
                None => return Err(invalid(format!("{flag} needs a value"))),
            },
        };
        if value.is_empty() {
            return Err(invalid(format!("{flag} needs a non-empty value")));
        }
        match flag {
            "--data" => options.data_dir = Some(PathBuf::from(value)),
            "--level" => options.level = Some(value),
            "--mod" => options.mods = Some(parse_mod_names(&value)?),
            "--set" => {
                match value.split_once('=') {
                    Some((key, _)) if !key.trim().is_empty() => options.set.push(value),
                    _ => {
                        return Err(invalid(format!(
                            "--set {value:?} is not KEY=VALUE (for example --set vsync=off)"
                        )));
                    }
                };
            }
            _ => {
                validate_endpoint(&value)
                    .map_err(|why| invalid(format!("--connect {value}: {why}")))?;
                options.connect = Some(value);
            }
        }
    }
    if options.connect.is_some() && options.listen {
        return Err(invalid("--connect and --listen cannot be combined"));
    }
    Ok(Parsed::Run(Box::new(options)))
}

/// The names of `--mod`: separated by commas, semicolons or white space; `none` alone is the plain game.
fn parse_mod_names(value: &str) -> Result<Vec<String>> {
    let names: Vec<String> = value
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect();
    match names.as_slice() {
        [] => Err(invalid("--mod needs a mod name, or `none`")),
        [one] if one.eq_ignore_ascii_case("none") => Ok(Vec::new()),
        _ if names.iter().any(|n| n.eq_ignore_ascii_case("none")) => Err(invalid(
            "--mod: `none` is the plain game and cannot be listed with other mods",
        )),
        _ => Ok(names),
    }
}

fn unknown(arg: &str) -> Error {
    invalid(format!("unknown argument '{arg}'; try --help"))
}

/// `HOST`, `HOST:PORT`, `[IPV6]` or `[IPV6]:PORT` with a port from 1 to 65535.
fn validate_endpoint(text: &str) -> std::result::Result<(), String> {
    fn port(text: &str) -> std::result::Result<(), String> {
        match text.parse::<u16>() {
            Ok(p) if p != 0 => Ok(()),
            _ => Err(format!("{text:?} is not a port from 1 to 65535")),
        }
    }
    if text.is_empty() || text.contains(char::is_whitespace) {
        return Err("expected HOST or HOST:PORT without spaces".into());
    }
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest
            .split_once(']')
            .ok_or_else(|| "missing the closing ']' of the IPv6 address".to_owned())?;
        if host.is_empty() {
            return Err("empty IPv6 address".into());
        }
        return match after.strip_prefix(':') {
            _ if after.is_empty() => Ok(()),
            Some(p) => port(p),
            None => Err("expected ':PORT' after the ']'".into()),
        };
    }
    match text.matches(':').count() {
        0 => Ok(()),
        1 => {
            let (host, p) = text.split_once(':').unwrap_or((text, ""));
            if host.is_empty() {
                return Err("the host is empty".into());
            }
            port(p)
        }
        _ => Err("wrap an IPv6 address in brackets, like [::1]:27960".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn parse(args: &[&str]) -> Result<Parsed> {
        parse_launch_options(args.iter().map(|s| (*s).to_owned()))
    }

    fn run(args: &[&str]) -> LaunchOptions {
        match parse(args).unwrap() {
            Parsed::Run(o) => *o,
            other => panic!("expected Run, got {other:?}"),
        }
    }

    fn err(args: &[&str]) -> String {
        parse(args).unwrap_err().to_string()
    }

    #[test]
    fn mod_names_are_a_list_and_none_is_the_plain_game() {
        assert_eq!(run(&[]).mods, None);
        let o = run(&["--mod", "Sam2Renovation.mod,Other"]);
        assert_eq!(
            o.mods,
            Some(vec!["Sam2Renovation.mod".to_owned(), "Other".to_owned()])
        );
        assert_eq!(
            run(&["--mod=a; b"]).mods,
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
        assert_eq!(run(&["--mod", "NONE"]).mods, Some(Vec::new()));
        assert!(err(&["--mod", "none,a"]).contains("none"));
        assert!(err(&["--mod", ",;"]).contains("--mod"));
        assert!(err(&["--mod", "a", "--mod", "b"]).contains("twice"));
    }

    #[test]
    fn no_arguments_give_the_defaults() {
        assert_eq!(run(&[]), LaunchOptions::default());
    }

    #[test]
    fn every_client_option_is_read() {
        let o = run(&[
            "--data",
            "D:/Games/SS2",
            "--level",
            "1_1_jungle",
            "--portable",
        ]);
        assert_eq!(o.data_dir, Some(PathBuf::from("D:/Games/SS2")));
        assert_eq!(o.level.as_deref(), Some("1_1_jungle"));
        assert!(o.portable && !o.listen && o.connect.is_none());

        let o = run(&["--listen"]);
        assert!(o.listen);
        let o = run(&["--connect", "example.org:27960"]);
        assert_eq!(o.connect.as_deref(), Some("example.org:27960"));
    }

    #[test]
    fn the_equals_form_works_like_the_separate_form() {
        let a = run(&["--data=C:/SS2", "--level=dm_stadium"]);
        let b = run(&["--data", "C:/SS2", "--level", "dm_stadium"]);
        assert_eq!(a, b);
    }

    #[test]
    fn help_and_version_are_recognised() {
        for flag in ["--help", "-h"] {
            assert!(matches!(parse(&[flag]), Ok(Parsed::Help)));
        }
        for flag in ["--version", "-V"] {
            assert!(matches!(parse(&[flag]), Ok(Parsed::Version)));
        }
    }

    #[test]
    fn unknown_arguments_are_errors_that_point_to_help() {
        for args in [&["--bogus"][..], &["stray"], &["--data", "d", "extra"]] {
            let m = err(args);
            assert!(m.contains("--help"), "{m}");
        }
        assert!(err(&["--bogus"]).contains("--bogus"));
    }

    #[test]
    fn a_value_flag_without_a_value_names_the_flag() {
        for flag in ["--data", "--level", "--connect"] {
            let m = err(&[flag]);
            assert!(m.contains(flag) && m.contains("needs a value"), "{m}");
        }
        // the next word is another flag: the value is missing, not "--level"
        let m = err(&["--data", "--level", "x"]);
        assert!(m.contains("--data") && m.contains("needs a value"), "{m}");
    }

    #[test]
    fn empty_and_repeated_options_are_errors() {
        assert!(err(&["--level="]).contains("--level"));
        let m = err(&["--data", "a", "--data", "b"]);
        assert!(m.contains("--data") && m.contains("twice"), "{m}");
        assert!(err(&["--portable", "--portable"]).contains("twice"));
    }

    #[test]
    fn connecting_and_listening_cannot_be_combined() {
        let m = err(&["--connect", "host", "--listen"]);
        assert!(m.contains("--connect") && m.contains("--listen"), "{m}");
    }

    #[test]
    fn connect_accepts_hosts_ports_and_bracketed_ipv6() {
        for ok in ["host", "host:27960", "127.0.0.1:1", "[::1]:27960", "[::1]"] {
            assert!(parse(&["--connect", ok]).is_ok(), "{ok}");
        }
        for bad in [
            ":27960",
            "host:0",
            "host:65536",
            "host:abc",
            "::1",
            "a b",
            "[::1",
        ] {
            let m = err(&["--connect", bad]);
            assert!(m.contains("--connect"), "{bad}: {m}");
        }
    }

    #[test]
    fn set_overrides_are_collected_in_order_and_may_repeat() {
        let o = run(&["--set", "vsync=off", "--set=master_volume=0.5"]);
        assert_eq!(o.set, ["vsync=off", "master_volume=0.5"]);
    }

    #[test]
    fn set_needs_a_key_value_pair() {
        for args in [&["--set", "vsync"][..], &["--set", "=1"], &["--set="]] {
            let m = err(args);
            assert!(m.contains("--set"), "{m}");
        }
        let m = err(&["--set", "vsync"]);
        assert!(m.contains("KEY=VALUE"), "{m}");
        assert!(err(&["--set"]).contains("needs a value"));
    }

    #[test]
    fn set_values_feed_the_settings_overrides() {
        let o = run(&["--set", "vsync=off", "--set", "fullscreen=1"]);
        let mut settings = crate::settings::Settings::default();
        settings.apply_overrides(&o.set).unwrap();
        assert!(!settings.vsync && settings.fullscreen);
    }

    #[test]
    fn usage_lists_the_options() {
        let client = usage("ss2-app");
        for needle in [
            "ss2-app",
            "--connect",
            "--level",
            "--data",
            "--portable",
            "--set",
            "--help",
        ] {
            assert!(client.contains(needle), "{needle}\n{client}");
        }
        // T12-039: the app hosts with `--host` and says so itself; this one it only refuses.
        assert!(!client.contains("--listen"), "{client}");
    }
}
