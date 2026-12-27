//! The server's settings file (T08-020, T08-131): what the command line can say, to keep.
//!
//! A TOML file. A key that is missing leaves the choice to the game, and an **unknown key is an error** (a typo such as
//! `max_player = 4` must not silently leave the limit where it was). Every problem is reported at once. An option on the
//! command line wins over its key. The password is never printed: `Debug` hides it.

use std::fmt;

use serde::Deserialize;

/// The most players of a server: the game has eight seats, and the one of the machine it runs on stays empty.
pub const MOST_PLAYERS: u8 = 7;
/// The longest password, in bytes.
const LONGEST_PASSWORD: usize = 128;
/// The words `log_level` takes.
const LOG_LEVELS: [&str; 6] = ["off", "error", "warn", "info", "debug", "trace"];

/// A settings file that could not be read.
#[derive(Debug)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for ConfigError {}

/// What can be set, each with the option of the command line it stands for.
#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerSettings {
    /// `--name`: the name players see (1 to 64 characters).
    pub name: Option<String>,
    /// `--host`: the UDP port to listen on.
    pub port: Option<u16>,
    /// `--max-players`: how many can play at once (1 to [`MOST_PLAYERS`]).
    pub max_players: Option<u8>,
    /// `--password`: what players have to type; `None` for an open server.
    pub password: Option<String>,
    /// `--level`: the level to start in.
    pub level: Option<String>,
    /// `--data`: the folder with the Serious Sam 2 install.
    pub data_dir: Option<String>,
    /// `--log-level`: `off`, `error`, `warn`, `info`, `debug` or `trace`.
    pub log_level: Option<String>,
}

impl fmt::Debug for ServerSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerSettings")
            .field("name", &self.name)
            .field("port", &self.port)
            .field("max_players", &self.max_players)
            .field("password", &self.password.as_ref().map(|_| "<set>"))
            .field("level", &self.level)
            .field("data_dir", &self.data_dir)
            .field("log_level", &self.log_level)
            .finish()
    }
}

/// Whether `text` can stand after an option: not empty, and not taken for the next option.
fn is_value(text: &str) -> bool {
    !text.is_empty() && !text.starts_with("--") && !text.contains('\0')
}

impl ServerSettings {
    /// Read a settings file's text.
    ///
    /// # Errors
    /// It is no TOML, or has an unknown key or a value of the wrong kind.
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        toml::from_str(text).map_err(|e| ConfigError(e.to_string()))
    }

    /// Every problem with the values, as sentences; empty when the settings are usable.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(name) = &self.name
            && (!is_value(name) || name.chars().count() > 64 || name.chars().any(char::is_control))
        {
            problems.push("name must be 1 to 64 characters, without control characters".to_owned());
        }
        if self.port == Some(0) {
            problems.push("port must be from 1 to 65535".to_owned());
        }
        if let Some(n) = self.max_players
            && !(1..=MOST_PLAYERS).contains(&n)
        {
            problems.push(format!("max_players {n} is not from 1 to {MOST_PLAYERS}"));
        }
        if let Some(password) = &self.password
            && (password.is_empty() || password.len() > LONGEST_PASSWORD || password.contains('\0'))
        {
            problems.push(format!(
                "password must be 1 to {LONGEST_PASSWORD} bytes (leave it out for an open server)"
            ));
        }
        for (key, value) in [("level", &self.level), ("data_dir", &self.data_dir)] {
            if let Some(value) = value
                && !is_value(value)
            {
                problems.push(format!("{key} {value:?} cannot be used"));
            }
        }
        if let Some(level) = &self.log_level
            && !LOG_LEVELS.iter().any(|l| l.eq_ignore_ascii_case(level))
        {
            problems.push(format!(
                "log_level {level:?} is not one of {}",
                LOG_LEVELS.join(", ")
            ));
        }
        problems
    }

    /// These settings as options of the game, without those `given` on the command line.
    pub fn arguments(&self, given: &[String]) -> Vec<String> {
        let port = self.port.map(|n| n.to_string());
        let players = self.max_players.map(|n| n.to_string());
        let mut out = Vec::new();
        for (option, value) in [
            ("--name", &self.name),
            ("--host", &port),
            ("--max-players", &players),
            ("--password", &self.password),
            ("--level", &self.level),
            ("--data", &self.data_dir),
            ("--log-level", &self.log_level),
        ] {
            let is_given = given.iter().any(|word| {
                word.strip_prefix(option)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
            });
            if let Some(value) = value
                && !is_given
            {
                out.extend([option.to_owned(), value.clone()]);
            }
        }
        out
    }

    /// An example file that names every key.
    pub fn example_toml() -> String {
        format!(
            "# Settings of ss2-server: take the # off a line to use it. Start with: ss2-server --config server.toml\n\
             # A key that is not listed here is an error, so a typo is caught.\n\n\
             # The folder with your own Serious Sam 2 install. In \"...\" write / or \\\\, or use '...' as here.\n\
             # data_dir = 'C:\\Games\\Serious Sam 2'\n\n\
             # The name players see.\n\
             # name = \"Our server\"\n\n\
             # The UDP port to listen on: the one to open in a firewall.\n\
             # port = 25600\n\n\
             # How many can play at once, 1 to {MOST_PLAYERS}.\n\
             # max_players = 4\n\n\
             # What players have to type to get in. Without this line everybody may join.\n\
             # password = \"a word\"\n\n\
             # The level to start in.\n\
             # level = \"1_1_jungle\"\n\n\
             # off, error, warn, info, debug or trace.\n\
             # log_level = \"info\"\n"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
        name = "Sirius Co-op"
        port = 30000
        max_players = 7
        password = "--hunter 2"
        level = "2_1_swamp"
        data_dir = 'D:\Serious Sam 2'
        log_level = "Debug"
    "#;

    fn words(text: &[&str]) -> Vec<String> {
        text.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn an_empty_file_leaves_everything_to_the_game() {
        let s = ServerSettings::from_toml("").unwrap();
        assert_eq!(s, ServerSettings::default());
        assert!(s.problems().is_empty());
        assert!(s.arguments(&[]).is_empty());
    }

    #[test]
    fn every_key_becomes_the_option_it_stands_for() {
        let s = ServerSettings::from_toml(FULL).unwrap();
        assert!(s.problems().is_empty(), "{:?}", s.problems());
        assert_eq!(
            s.arguments(&[]),
            words(&[
                "--name",
                "Sirius Co-op",
                "--host",
                "30000",
                "--max-players",
                "7",
                "--password",
                "--hunter 2",
                "--level",
                "2_1_swamp",
                "--data",
                "D:\\Serious Sam 2",
                "--log-level",
                "Debug",
            ])
        );
    }

    #[test]
    fn the_command_line_wins_over_the_file() {
        let s = ServerSettings::from_toml(FULL).unwrap();
        let given = words(&["--host", "27000", "--level=1_1_jungle", "--names"]);
        let args = s.arguments(&given);
        assert!(!args.contains(&"--host".to_owned()), "{args:?}");
        assert!(!args.contains(&"--level".to_owned()), "{args:?}");
        assert!(
            args.contains(&"--name".to_owned()) && args.contains(&"--log-level".to_owned()),
            "only the option itself counts: {args:?}"
        );
    }

    #[test]
    fn an_unknown_key_or_a_wrong_type_is_an_error_naming_it() {
        let typo = ServerSettings::from_toml("max_player = 4").unwrap_err();
        assert!(typo.to_string().contains("max_player"), "{typo}");
        let wrong = ServerSettings::from_toml("max_players = \"four\"").unwrap_err();
        assert!(wrong.to_string().contains("max_players"), "{wrong}");
        assert!(ServerSettings::from_toml("port = 65536").is_err());
        assert!(ServerSettings::from_toml("this is not toml").is_err());
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let s = ServerSettings {
            name: Some("two\nlines".into()),
            port: Some(0),
            max_players: Some(8),
            password: Some("x".repeat(200)),
            level: Some("--dedicated".into()),
            data_dir: Some(String::new()),
            log_level: Some("loud".into()),
        };
        let problems = s.problems();
        for key in [
            "name",
            "port",
            "max_players",
            "password",
            "level",
            "data_dir",
            "log_level",
        ] {
            assert!(
                problems.iter().any(|p| p.starts_with(key)),
                "{key} in {problems:?}"
            );
        }
        assert_eq!(problems.len(), 7, "{problems:?}");
    }

    #[test]
    fn the_password_never_appears_in_debug_output() {
        let shown = format!("{:?}", ServerSettings::from_toml(FULL).unwrap());
        assert!(!shown.contains("hunter"), "{shown}");
        assert!(shown.contains("<set>"), "it says that one is set: {shown}");
        assert!(!format!("{:?}", ServerSettings::default()).contains("<set>"));
    }

    #[test]
    fn the_example_is_a_valid_file_and_so_is_each_line_of_it() {
        let example = ServerSettings::example_toml();
        assert_eq!(
            ServerSettings::from_toml(&example).unwrap(),
            ServerSettings::default()
        );
        let used: String = example
            .lines()
            .filter_map(|l| l.strip_prefix("# ").filter(|l| l.contains(" = ")))
            .map(|l| format!("{l}\n"))
            .collect();
        let s = ServerSettings::from_toml(&used).unwrap();
        assert!(s.problems().is_empty(), "{:?}", s.problems());
        assert_eq!(s.arguments(&[]).len(), 14, "all seven keys: {used}");
    }
}
