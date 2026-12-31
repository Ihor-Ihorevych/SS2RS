//! `ss2-server` — a co-op server that nobody plays on, without a window.
//!
//! The server is the game itself (`ss2-app --dedicated`, T08-004), so that it plays by the same rules. This program is the
//! name people look for (T08-131): it reads a settings file if it is given one, and starts the game that lies beside it.
//! See `docs/DEDICATED_SERVER.md`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use ss2_server::config::ServerSettings;

/// The game's program.
const GAME: &str = if cfg!(windows) {
    "ss2-app.exe"
} else {
    "ss2-app"
};

const HELP: &str = "usage: ss2-server [options]

Hosts a co-op game that nobody plays on this machine, without a window. It starts the game (ss2-app), which has to lie in
the same folder, and it needs the files of your own Serious Sam 2 install. Players join with MULTIPLAYER > SPECIFY SERVER.

  --data DIR             the folder with your Serious Sam 2 install (not needed when the game was played on this machine)
  --host PORT            the UDP port to listen on (25600)
  --name NAME            the name players see
  --password WORD        what players have to type to get in
  --max-players N        how many can play at once, 1 to 7 (4)
  --level NAME           the level to start in (1_1_jungle); last: go on where the game was when the server ended
  --vote-level           the players may choose another level: more than half of them write !map LEVEL in the chat
  --mod NAME[,NAME]...   the mods to play, as their .mod names; --mod none: no mod. Without it the server plays what the account
                         running it chose in the game's MODS page (mods.toml), else the install's Content/CurrentMod.txt.
                         Players need the same mods or they are refused.
  --set KEY=VALUE        the difficulty or a rule of the game (repeatable), e.g. --set difficulty=hard --set friendly_fire=on
  --log-level LEVEL      off, error, warn, info (default), debug, trace
  --config FILE          read these from a file; an option on the command line wins
  --print-config         print an example of that file and exit
  -h, --help             show this text
  -V, --version          show the version

Type status, kick NUMBER, map LEVEL or quit while it runs; Ctrl+C is quit too.
";

/// What a run of this program should do.
#[derive(Debug, PartialEq)]
enum Ask {
    /// Print this text and exit successfully.
    Print(String),
    /// Start the game with these arguments.
    Serve(Vec<String>),
}

/// Take what is ours out of the arguments; the rest is the game's to judge.
fn ask(
    args: impl IntoIterator<Item = String>,
    read: &dyn Fn(&Path) -> std::io::Result<String>,
) -> Result<Ask, String> {
    let (mut config, mut rest) = (None, Vec::new());
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Ask::Print(HELP.to_owned())),
            "-V" | "--version" => {
                return Ok(Ask::Print(format!(
                    "ss2-server {}\n",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            "--print-config" => return Ok(Ask::Print(ServerSettings::example_toml())),
            "--config" => config = Some(args.next().ok_or("--config needs a file name")?),
            // Said for it below.
            "--dedicated" => {}
            _ => match arg.strip_prefix("--config=") {
                Some(file) => config = Some(file.to_owned()),
                None => rest.push(arg),
            },
        }
    }
    let settings = match config {
        Some(file) => {
            let text = read(Path::new(&file)).map_err(|e| format!("cannot read {file}: {e}"))?;
            let settings = ServerSettings::from_toml(&text).map_err(|e| format!("{file}: {e}"))?;
            let problems = settings.problems();
            if !problems.is_empty() {
                return Err(format!("{file}:\n  {}", problems.join("\n  ")));
            }
            settings
        }
        None => ServerSettings::default(),
    };
    let mut words = vec!["--dedicated".to_owned()];
    words.extend(settings.arguments(&rest));
    words.extend(rest);
    Ok(Ask::Serve(words))
}

/// The game in the folder of this program.
fn game() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| format!("cannot find its own folder: {e}"))?;
    let game = me.with_file_name(GAME);
    if game.is_file() {
        return Ok(game);
    }
    Err(format!(
        "{GAME} is not here: {}. The server is the game without a player: keep both files of the package in one folder.",
        game.display()
    ))
}

/// Become the game: a service manager's signals and the exit code are its own.
#[cfg(unix)]
fn serve(game: &Path, args: &[String]) -> Result<ExitCode, String> {
    use std::os::unix::process::CommandExt as _;
    let e = Command::new(game).args(args).exec();
    Err(format!("{} does not start: {e}", game.display()))
}

/// Start the game in this console and wait for it.
#[cfg(not(unix))]
fn serve(game: &Path, args: &[String]) -> Result<ExitCode, String> {
    // Ctrl+C reaches both. The game tells its players and ends; this one waits for that.
    #[cfg(windows)]
    if let Err(e) = ctrlc::set_handler(|| {}) {
        eprintln!("ss2-server: Ctrl+C will not wait for the game to end: {e}");
    }
    let status = Command::new(game)
        .args(args)
        .status()
        .map_err(|e| format!("{} does not start: {e}", game.display()))?;
    let code = status.code().and_then(|c| u8::try_from(c).ok());
    Ok(ExitCode::from(code.unwrap_or(1)))
}

/// The console of a double click closes with the program: leave it open until what went wrong was read.
fn wait_to_be_read() {
    use std::io::IsTerminal as _;
    if cfg!(windows) && std::env::args_os().len() == 1 && std::io::stdin().is_terminal() {
        eprintln!("\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned());
    let words = match ask(args, &|path| std::fs::read_to_string(path)) {
        Ok(Ask::Print(text)) => {
            print!("{text}");
            return ExitCode::SUCCESS;
        }
        Ok(Ask::Serve(words)) => words,
        Err(message) => {
            eprintln!("ss2-server: {message}");
            return ExitCode::from(2);
        }
    };
    let code = game()
        .and_then(|game| serve(&game, &words))
        .unwrap_or_else(|message| {
            eprintln!("ss2-server: {message}");
            ExitCode::FAILURE
        });
    if code != ExitCode::SUCCESS {
        wait_to_be_read();
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What it does with `args` when each file it asks for holds `file`.
    fn asked(args: &[&str], file: Option<&'static str>) -> Result<Ask, String> {
        ask(args.iter().map(|s| (*s).to_owned()), &|_| {
            file.map(str::to_owned)
                .ok_or_else(|| std::io::ErrorKind::NotFound.into())
        })
    }

    fn started(args: &[&str], file: Option<&'static str>) -> String {
        match asked(args, file) {
            Ok(Ask::Serve(words)) => words.join(" "),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn it_starts_the_game_without_a_player_and_hands_on_what_it_is_told() {
        assert_eq!(started(&[], None), "--dedicated");
        assert_eq!(
            started(
                &["--level", "2_1_swamp", "--host", "27000", "--dedicated"],
                None
            ),
            "--dedicated --level 2_1_swamp --host 27000"
        );
    }

    #[test]
    fn a_mod_option_goes_to_the_game_as_it_is() {
        assert_eq!(
            started(&["--mod", "Sam2Renovation.mod,Other"], None),
            "--dedicated --mod Sam2Renovation.mod,Other"
        );
        assert_eq!(started(&["--mod=none"], None), "--dedicated --mod=none");
    }

    #[test]
    fn a_settings_file_is_read_and_the_command_line_wins() {
        let file = Some("port = 27000\nmax_players = 6");
        for named in [&["--config", "s.toml"][..], &["--config=s.toml"]] {
            assert_eq!(
                started(named, file),
                "--dedicated --host 27000 --max-players 6"
            );
        }
        assert_eq!(
            started(&["--config", "s.toml", "--host", "1"], file),
            "--dedicated --max-players 6 --host 1"
        );
    }

    #[test]
    fn a_file_that_is_missing_or_wrong_is_refused_with_its_name() {
        let refused = |file| asked(&["--config", "s.toml"], file).unwrap_err();
        assert!(refused(None).contains("cannot read s.toml"));
        assert!(refused(Some("max_player = 3")).contains("max_player"));
        let both = refused(Some("max_players = 0\nport = 0"));
        assert!(both.contains("max_players") && both.contains("port"));
        assert!(asked(&["--config"], None).unwrap_err().contains("file"));
    }

    #[test]
    fn it_answers_what_is_asked_of_itself() {
        let printed = |arg| match asked(&[arg], None) {
            Ok(Ask::Print(text)) => text,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            printed("--version"),
            format!("ss2-server {}\n", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(printed("--print-config"), ServerSettings::example_toml());
        let help = printed("--help");
        // T13-041: the mods a server plays are the operator's to know about.
        assert!(help.contains("  --mod NAME"), "{help}");
        assert!(
            help.contains("--mod none") && help.contains("CurrentMod.txt"),
            "{help}"
        );
        // Every option a settings file stands for is told.
        let all = "name = \"a\"\nport = 1\nmax_players = 1\npassword = \"a\"\nlevel = \"a\"\ndata_dir = \"a\"\nlog_level = \"off\"\nvote_level = true";
        for option in started(&["--config", "s"], Some(all))
            .split_whitespace()
            .filter(|w| w.starts_with("--") && *w != "--dedicated")
        {
            assert!(help.contains(&format!("  {option} ")), "{option}");
        }
    }
}
