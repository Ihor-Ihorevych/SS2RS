//! The server's settings file (T08-020, T08-131): what the command line can say, to keep.
//!
//! A TOML file. A key that is missing leaves the choice to the game, and an **unknown key is an error** (a typo such as
//! `max_player = 4` must not silently leave the limit where it was). Every problem is reported at once. An option on the
//! command line wins over its key. The password is never printed: `Debug` hides it.

use std::collections::BTreeMap;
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
    /// `--level`: the level to start in (`last`: where the game was when the server ended).
    pub level: Option<String>,
    /// `--vote-level`: the players may choose the level.
    pub vote_level: bool,
    /// `--data`: the folder with the Serious Sam 2 install.
    pub data_dir: Option<String>,
    /// `--log-level`: `off`, `error`, `warn`, `info`, `debug` or `trace`.
    pub log_level: Option<String>,
    /// `--set difficulty=`: how hard the game is.
    pub difficulty: Option<String>,
    /// `--set RULE=`, each: the rules of the game, which the game knows and checks.
    pub rules: BTreeMap<String, Rule>,
}

/// The value of a rule.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Rule {
    /// On or off.
    Switch(bool),
    /// A number.
    Count(i64),
    /// As the game writes it.
    Word(String),
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Switch(on) => f.write_str(if *on { "on" } else { "off" }),
            Self::Count(n) => write!(f, "{n}"),
            Self::Word(word) => f.write_str(word),
        }
    }
}

impl fmt::Debug for ServerSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerSettings")
            .field("name", &self.name)
            .field("port", &self.port)
            .field("max_players", &self.max_players)
            .field("password", &self.password.as_ref().map(|_| "<set>"))
            .field("level", &self.level)
            .field("vote_level", &self.vote_level)
            .field("data_dir", &self.data_dir)
            .field("log_level", &self.log_level)
            .field("difficulty", &self.difficulty)
            .field("rules", &self.rules)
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
        for (key, value) in [
            ("level", &self.level),
            ("data_dir", &self.data_dir),
            ("difficulty", &self.difficulty),
        ] {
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
        for (rule, value) in &self.rules {
            if !is_value(rule) || rule.contains('=') || !is_value(&value.to_string()) {
                problems.push(format!("rules: {rule:?} cannot be used"));
            }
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
        if self.vote_level && !given.iter().any(|word| word == "--vote-level") {
            out.push("--vote-level".to_owned());
        }
        // `--set` may stand there many times, and the last one wins: those on the command line come after these.
        let difficulty = self.difficulty.iter().map(|d| ("difficulty", d.clone()));
        let rules = self.rules.iter().map(|(r, v)| (r.as_str(), v.to_string()));
        for (key, value) in difficulty.chain(rules) {
            out.extend(["--set".to_owned(), format!("{key}={value}")]);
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
             # The level to start in; \"last\" goes on where the game was when the server ended.\n\
             # level = \"1_1_jungle\"\n\n\
             # Whether the players may choose another level: more than half of them write !map LEVEL in the chat.\n\
             # vote_level = false\n\n\
             # off, error, warn, info, debug or trace.\n\
             # log_level = \"info\"\n\n\
             # tourist, easy, normal, hard or serious.\n\
             # difficulty = \"normal\"\n\n\
             # The rules of the game: those of COOPERATIVE SETTINGS in the menu. This part has to stay the last one.\n\
             # [rules]\n\
             # use_lives = true\n\
             # max_lives = 3\n\
             # respawn_in_place = true\n\
             # friendly_fire = false\n\
             # rocket_jumping = false\n\
             # infinite_ammo = false\n\
             # weapons_stay = true\n\
             # ammo_stays = true\n\
             # health_armor_stay = true\n\
             # disable_serious_bombs = false\n\
             # enemy_multiplier = 1\n\
             # extra_enemy_strength = 0\n\
             # enemy_multiplier_per_player = 0\n\
             # enemy_strength_per_player = 50\n"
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
        difficulty = "hard"
        [rules]
        friendly_fire = true
        max_lives = 9
        weapons_stay = "off"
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
                "--set",
                "difficulty=hard",
                "--set",
                "friendly_fire=on",
                "--set",
                "max_lives=9",
                "--set",
                "weapons_stay=off",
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
            vote_level: false,
            data_dir: Some(String::new()),
            log_level: Some("loud".into()),
            difficulty: Some(String::new()),
            rules: BTreeMap::from([("a=b".into(), Rule::Switch(true))]),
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
            "difficulty",
            "rules",
        ] {
            assert!(
                problems.iter().any(|p| p.starts_with(key)),
                "{key} in {problems:?}"
            );
        }
        assert_eq!(problems.len(), 9, "{problems:?}");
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
            .filter_map(|l| l.strip_prefix("# "))
            .filter(|l| l.contains(" = ") || *l == "[rules]")
            .map(|l| format!("{l}\n"))
            .collect();
        let s = ServerSettings::from_toml(&used).unwrap();
        assert!(s.problems().is_empty(), "{:?}", s.problems());
        assert_eq!(s.arguments(&[]).len(), 2 * (8 + 14), "every key: {used}");
        // T08-177: a switch, which has no value of its own.
        let votes = ServerSettings::from_toml("vote_level = true").unwrap();
        assert_eq!(votes.arguments(&[]), ["--vote-level"]);
        assert!(votes.arguments(&["--vote-level".to_owned()]).is_empty());
    }
}
