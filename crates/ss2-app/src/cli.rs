//! Command-line parsing for `ss2-app`.

use ss2_core::cli::{LaunchOptions, Parsed, parse_launch_options};
use ss2_ui::ScreenId;
use std::path::PathBuf;

/// `--at S`, `--script S`, `--eye X,Y,Z`, `--look X,Y,Z` of a level screenshot (T07-059): a diagnostic to see a
/// mover's children (or what the level's scripts animate) at two moments, not part of play.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LevelView {
    /// Seconds every mover plays its animation (looping) before the shot; 0 shoots the level as spawned.
    pub at: f32,
    /// Seconds the level's scripts run before the shot (T09-106): clips they start on static models and
    /// characters are posed at that time; 0 shoots the level without running its scripts.
    pub script: f32,
    /// Draw no clip a script started (`--no-clips`, with `--script`): the same shot without them, to compare.
    pub no_clips: bool,
    /// Draw no particle effect (`--no-particles`, T04-013): the same shot without them, to compare.
    pub no_particles: bool,
    /// The camera position; `None` stands at the level's start.
    pub eye: Option<[f32; 3]>,
    /// The point the camera looks at (needs `eye`); `None` keeps the start's heading.
    pub look: Option<[f32; 3]>,
    /// A player's bullet fired from the eye towards this point before the scripts run (`--shoot X,Y,Z`, with
    /// `--eye` and `--script`, T09-145): the prop it meets takes it, so a platform it lets go has swung by
    /// the time of the shot.
    pub shoot: Option<[f32; 3]>,
    /// Draw the HUD over the shot (`--hud`, T10-003) with these values; `None` draws none.
    pub hud: Option<HudShot>,
}

/// The values a level screenshot's HUD shows (`--hud`, `--health`, `--armor`, `--weapon`, `--ammo`, `--hit`, `--lives`,
/// `--score`): the shot has no player, so the numbers a game would read from the session are given here, and the
/// level's own script lines (`--script`) are queued on the HUD as the game does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudShot {
    /// The player's health (default 100).
    pub health: Option<f32>,
    /// The player's armour (default 0: the armour element is not drawn).
    pub armor: Option<f32>,
    /// The weapon in hand (a `WeaponIndex`; default the Colt) and so the ammunition icon shown.
    pub weapon: Option<u16>,
    /// The ammunition of that weapon (default 40).
    pub ammo: Option<u32>,
    /// A hit just taken: the direction towards its source in the player's frame (`x` right, `y` up, `z` ahead)
    /// and the damage (`--hit X,Y,Z,AMOUNT`).
    pub hit: Option<[f32; 4]>,
    /// The weapon in the left hand (`--left-weapon N`, T10-201; default none), with 25 of its ammunition.
    pub left_weapon: Option<u16>,
    /// The hand grenades carried (`--grenades N`, T10-201; default none).
    pub grenades: Option<u32>,
    /// The lives left (default none: no lives element).
    pub lives: Option<u32>,
    /// The score (default 0).
    pub score: Option<i64>,
    /// The shots left of a ride the player sits in (`--ride-ammo N`, T09-246): shows the player's helicopter's
    /// vehicle element (80 of 100 health) and its ammunition element; default none (on foot).
    pub ride_ammo: Option<i64>,
    /// How frozen the player is, 0 to 1 (`--freezing F`, T10-039): the frozen element.
    pub freezing: Option<f32>,
    /// How full the air bar is, 0 to 1 (`--air F`, T10-039).
    pub air: Option<f32>,
    /// Seconds since a Serious Bomb went off (`--glare SECONDS`, T09-015k): the white-out of that moment.
    pub glare: Option<f32>,
    /// The script timer: seconds left and seconds it started with (`--timer LEFT,TOTAL`, T10-039).
    pub timer: Option<(f32, f32)>,
    /// The script counter: its count and the number it counts to (`--counter COUNT,TARGET`, T10-055).
    pub counter: Option<(i32, i32)>,
    /// A boss fight's health from 0 to 1 (`--boss F`, T10-039): Kwongo's element with his own picture.
    pub boss: Option<f32>,
    /// The sniper's scope over the shot at this zoom factor (`--sniper-scope F`, T09-015m), with a sample distance.
    pub sniper_scope: Option<f32>,
    /// Seconds the HUD has been running before the shot (default 0.6): how far a line has faded in and a flash
    /// has faded out.
    pub age: Option<f32>,
    /// Show the pickup line with a sample item (`--pickup`, T10-058); `--age` says how far into its effect.
    pub pickup: bool,
    /// Open Netricsa's mission page over the shot (`--netricsa`, T10-008): the objectives the level's scripts have
    /// listed by then (`--script`); none gives a sample list, to see the layout.
    pub netricsa: bool,
    /// With `--netricsa`, the left box shows the level's description and not its statistics
    /// (`--netricsa-description`, T10-052).
    pub netricsa_description: bool,
}

fn parse_vec3(name: &str, text: &str) -> Result<[f32; 3], String> {
    let bad = || format!("invalid {name} '{text}': expected X,Y,Z, e.g. 10,2.5,-4");
    let parts: Vec<f32> = text
        .split(',')
        .map(|p| p.trim().parse::<f32>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()
        .ok_or_else(bad)?;
    <[f32; 3]>::try_from(parts).map_err(|_| bad())
}

const USAGE: &str = "usage:\n  ss2-app [launch options] [--forget-data]   (see --help)\n  ss2-app --screenshot <main|single|difficulty|levels|options|pause|about|game_over> <out.png> [--size WxH]\n  ss2-app --level <name> --screenshot <out.png> [--size WxH] [--data <folder>] [--mod <name>[,<name>]]\n  ss2-app --smoke-frames <N>
  ss2-app --demo-compare <file.dem> [--out <folder>] [--data <folder>]
  ss2-app --demo-view <file.dem> [--at <s>[,<s>...]] [--screenshot <out.png>] [--size WxH] [--chase <units>] [--data <folder>]";

/// What `ss2-app` was asked to do.
#[derive(Debug, PartialEq)]
pub enum Mode {
    /// Open the window and run interactively.
    Window {
        /// The launch options.
        options: LaunchOptions,
        /// `--forget-data`: forget the remembered game folder first, so that the first-run wizard shows again.
        forget_data: bool,
        /// `--debug-shots`: draw the debug marks of shots over the game.
        debug_shots: bool,
        /// `--combo-weapons`: the session's combo weapons option (T09-037).
        combo_weapons: bool,
        /// `--chapter NAME` (T09-020g): start `--level` at its chapter of this name.
        chapter: Option<String>,
    },
    /// Print the usage text and exit.
    Help,
    /// Print the version and exit.
    Version,
    /// Render one menu screen offscreen to a PNG and exit.
    Screenshot {
        /// `None` is the level list.
        screen: Option<ScreenId>,
        out: PathBuf,
        size: (u32, u32),
    },
    /// Print the adapters, features and limits of the machine's graphics (T04-001b) and exit.
    GpuReport,
    /// Open the window, render this many frames, then exit (automated smoke test).
    Smoke { frames: u32 },
    /// Load a level and render it from its start offscreen to a PNG, then exit.
    LevelScreenshot {
        level: String,
        out: PathBuf,
        size: (u32, u32),
        data: Option<PathBuf>,
        /// `--mod NAME[,NAME]...` (T13-001b): shoot the level with these mods (`none` or no option: the plain game; the
        /// saved choice and the install's own are not read, so that a shot is the same on every machine).
        mods: Option<Vec<String>>,
        /// Where and when to look (T07-059), default: the level's start, time 0.
        view: LevelView,
    },
    /// Play one sound of the install through the audio engine (T06-001), to the speakers or captured to a WAV, then exit.
    PlaySound(crate::audio_out::PlaySound),
    /// Watch an original demo's recorded entities beside our own in the window, or render moments of it
    /// offscreen (T11-019).
    DemoView(crate::demo_view::DemoViewArgs),
    /// Replay an original demo's player path in our engine and write the comparison (T11-017).
    DemoCompare {
        demo: PathBuf,
        out: Option<PathBuf>,
        data: Option<PathBuf>,
    },
}

/// `--play-sound PATH [--volume V] [--capture OUT.wav] [--data DIR | --data=DIR]`.
fn parse_play_sound(mut it: impl Iterator<Item = String>) -> Result<Mode, String> {
    let path = it.next().ok_or_else(|| {
        format!(
            "--play-sound needs the path of a sound in the install
{USAGE}"
        )
    })?;
    let (mut capture, mut data, mut volume) = (None, None, 1.0f32);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next().ok_or_else(|| {
                format!(
                    "{name} needs a value
{USAGE}"
                )
            })
        };
        match arg.as_str() {
            "--capture" => capture = Some(PathBuf::from(value("--capture")?)),
            "--data" => data = Some(PathBuf::from(value("--data")?)),
            "--volume" => {
                let text = value("--volume")?;
                volume = text
                    .parse::<f32>()
                    .ok()
                    .filter(|v| (0.0..=1.0).contains(v))
                    .ok_or_else(|| format!("invalid volume '{text}': expected 0 to 1"))?;
            }
            other => match other.strip_prefix("--data=") {
                Some(d) => data = Some(PathBuf::from(d)),
                None => {
                    return Err(format!(
                        "unknown argument '{other}'
{USAGE}"
                    ));
                }
            },
        }
    }
    Ok(Mode::PlaySound(crate::audio_out::PlaySound {
        path,
        data,
        capture,
        volume,
    }))
}

/// `--demo-compare FILE [--out DIR] [--data DIR | --data=DIR]`.
fn parse_demo_compare(mut it: impl Iterator<Item = String>) -> Result<Mode, String> {
    let demo = PathBuf::from(it.next().ok_or_else(|| {
        format!(
            "--demo-compare needs a demo file
{USAGE}"
        )
    })?);
    let (mut out, mut data) = (None, None);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next().ok_or_else(|| {
                format!(
                    "{name} needs a value
{USAGE}"
                )
            })
        };
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(value("--out")?)),
            "--data" => data = Some(PathBuf::from(value("--data")?)),
            other => match other.strip_prefix("--data=") {
                Some(d) => data = Some(PathBuf::from(d)),
                None => {
                    return Err(format!(
                        "unknown argument '{other}'
{USAGE}"
                    ));
                }
            },
        }
    }
    Ok(Mode::DemoCompare { demo, out, data })
}

/// `--demo-view FILE [--at S[,S...]] [--screenshot OUT] [--size WxH] [--data DIR | --data=DIR] [--chase UNITS] [--frames N]`.
fn parse_demo_view(mut it: impl Iterator<Item = String>) -> Result<Mode, String> {
    let demo = PathBuf::from(it.next().ok_or_else(|| {
        format!(
            "--demo-view needs a demo file
{USAGE}"
        )
    })?);
    let mut args = crate::demo_view::DemoViewArgs {
        demo,
        at: Vec::new(),
        screenshot: None,
        size: (1280, 720),
        data: None,
        chase: 0.0,
        frames: None,
    };
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next().ok_or_else(|| {
                format!(
                    "{name} needs a value
{USAGE}"
                )
            })
        };
        match arg.as_str() {
            "--at" => {
                let text = value("--at")?;
                for part in text.split(',') {
                    let seconds: f64 = part
                        .trim()
                        .parse()
                        .ok()
                        .filter(|s: &f64| s.is_finite() && *s >= 0.0)
                        .ok_or_else(|| format!("invalid time '{part}' in --at: expected seconds, e.g. 12.5 or 3,9,15"))?;
                    args.at.push(seconds);
                }
            }
            "--screenshot" => args.screenshot = Some(PathBuf::from(value("--screenshot")?)),
            "--size" => args.size = parse_size(&value("--size")?)?,
            "--data" => args.data = Some(PathBuf::from(value("--data")?)),
            "--chase" => {
                let text = value("--chase")?;
                args.chase = text
                    .parse()
                    .ok()
                    .filter(|c: &f32| c.is_finite() && *c >= 0.0)
                    .ok_or_else(|| {
                        format!("invalid --chase '{text}': expected a distance in units")
                    })?;
            }
            "--frames" => {
                let text = value("--frames")?;
                args.frames = Some(
                    text.parse()
                        .ok()
                        .filter(|n: &u32| *n > 0)
                        .ok_or_else(|| format!("invalid --frames '{text}'"))?,
                );
            }
            other => match other.strip_prefix("--data=") {
                Some(d) => args.data = Some(PathBuf::from(d)),
                None => {
                    return Err(format!(
                        "unknown argument '{other}'
{USAGE}"
                    ));
                }
            },
        }
    }
    Ok(Mode::DemoView(args))
}

/// `--level NAME --screenshot OUT [--size WxH] [--data DIR | --data=DIR]`, in any order.
fn parse_level_screenshot(args: Vec<String>) -> Result<Mode, String> {
    let (mut level, mut out, mut size, mut data) = (None, None, (1280, 720), None);
    let mut mods = None;
    let mut view = LevelView::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .ok_or_else(|| format!("{name} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--level" => level = Some(value("--level")?),
            "--screenshot" => out = Some(PathBuf::from(value("--screenshot")?)),
            "--size" => size = parse_size(&value("--size")?)?,
            "--data" => data = Some(PathBuf::from(value("--data")?)),
            "--mod" => mods = Some(parse_mods(&value("--mod")?)?),
            "--at" => {
                let text = value("--at")?;
                view.at = text
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .ok_or_else(|| {
                        format!("invalid time '{text}' in --at: expected seconds, e.g. 12.5")
                    })?;
            }
            "--script" => {
                let text = value("--script")?;
                view.script = text
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .ok_or_else(|| {
                        format!("invalid time '{text}' in --script: expected seconds, e.g. 4.5")
                    })?;
            }
            "--no-clips" => view.no_clips = true,
            "--no-particles" => view.no_particles = true,
            "--eye" => view.eye = Some(parse_vec3("--eye", &value("--eye")?)?),
            "--look" => view.look = Some(parse_vec3("--look", &value("--look")?)?),
            "--shoot" => view.shoot = Some(parse_vec3("--shoot", &value("--shoot")?)?),
            "--hud" => {
                view.hud.get_or_insert_with(HudShot::default);
            }
            "--health" => hud_float(&mut view, "--health", &value("--health")?, |h, v| {
                h.health = Some(v)
            })?,
            "--armor" => hud_float(&mut view, "--armor", &value("--armor")?, |h, v| {
                h.armor = Some(v)
            })?,
            "--age" => hud_float(&mut view, "--age", &value("--age")?, |h, v| h.age = Some(v))?,
            "--pickup" => view.hud.get_or_insert_with(HudShot::default).pickup = true,
            "--netricsa" => view.hud.get_or_insert_with(HudShot::default).netricsa = true,
            "--netricsa-description" => {
                let shot = view.hud.get_or_insert_with(HudShot::default);
                shot.netricsa = true;
                shot.netricsa_description = true;
            }
            "--weapon" => {
                let text = value("--weapon")?;
                let index = text.parse::<u16>().map_err(|_| {
                    format!("invalid weapon '{text}' in --weapon: expected a weapon index, e.g. 6")
                })?;
                view.hud.get_or_insert_with(HudShot::default).weapon = Some(index);
            }
            "--ammo" => {
                let text = value("--ammo")?;
                let n = text
                    .parse::<u32>()
                    .map_err(|_| format!("invalid count '{text}' in --ammo"))?;
                view.hud.get_or_insert_with(HudShot::default).ammo = Some(n);
            }
            "--lives" => {
                let text = value("--lives")?;
                let n = text
                    .parse::<u32>()
                    .map_err(|_| format!("invalid count '{text}' in --lives"))?;
                view.hud.get_or_insert_with(HudShot::default).lives = Some(n);
            }
            "--score" => {
                let text = value("--score")?;
                let n = text
                    .parse::<i64>()
                    .map_err(|_| format!("invalid score '{text}' in --score"))?;
                view.hud.get_or_insert_with(HudShot::default).score = Some(n);
            }
            "--left-weapon" => {
                let text = value("--left-weapon")?;
                let n = text
                    .parse::<u16>()
                    .map_err(|_| format!("invalid weapon '{text}' in --left-weapon"))?;
                view.hud.get_or_insert_with(HudShot::default).left_weapon = Some(n);
            }
            "--grenades" => {
                let text = value("--grenades")?;
                let n = text
                    .parse::<u32>()
                    .map_err(|_| format!("invalid count '{text}' in --grenades"))?;
                view.hud.get_or_insert_with(HudShot::default).grenades = Some(n);
            }
            "--ride-ammo" => {
                let text = value("--ride-ammo")?;
                let n = text
                    .parse::<i64>()
                    .map_err(|_| format!("invalid count '{text}' in --ride-ammo"))?;
                view.hud.get_or_insert_with(HudShot::default).ride_ammo = Some(n);
            }
            "--freezing" => hud_float(&mut view, "--freezing", &value("--freezing")?, |h, v| {
                h.freezing = Some(v)
            })?,
            "--air" => hud_float(&mut view, "--air", &value("--air")?, |h, v| h.air = Some(v))?,
            "--glare" => hud_float(&mut view, "--glare", &value("--glare")?, |h, v| {
                h.glare = Some(v)
            })?,
            "--sniper-scope" => hud_float(
                &mut view,
                "--sniper-scope",
                &value("--sniper-scope")?,
                |h, v| h.sniper_scope = Some(v),
            )?,
            "--boss" => hud_float(&mut view, "--boss", &value("--boss")?, |h, v| {
                h.boss = Some(v)
            })?,
            "--timer" => {
                let text = value("--timer")?;
                let bad = || format!("invalid timer '{text}': expected LEFT,TOTAL, e.g. 45,60");
                let parts: Vec<f32> = text
                    .split(',')
                    .map(|p| p.trim().parse::<f32>().ok().filter(|v| v.is_finite()))
                    .collect::<Option<_>>()
                    .ok_or_else(bad)?;
                let [left, total] = <[f32; 2]>::try_from(parts).map_err(|_| bad())?;
                view.hud.get_or_insert_with(HudShot::default).timer = Some((left, total));
            }
            "--counter" => {
                let text = value("--counter")?;
                let bad = || format!("invalid counter '{text}': expected COUNT,TARGET, e.g. 3,12");
                let parts: Vec<i32> = text
                    .split(',')
                    .map(|p| p.trim().parse::<i32>().ok())
                    .collect::<Option<_>>()
                    .ok_or_else(bad)?;
                let [count, target] = <[i32; 2]>::try_from(parts).map_err(|_| bad())?;
                view.hud.get_or_insert_with(HudShot::default).counter = Some((count, target));
            }
            "--hit" => {
                let text = value("--hit")?;
                let bad = || format!("invalid hit '{text}': expected X,Y,Z,AMOUNT, e.g. -1,0,0,30");
                let parts: Vec<f32> = text
                    .split(',')
                    .map(|p| p.trim().parse::<f32>().ok().filter(|v| v.is_finite()))
                    .collect::<Option<_>>()
                    .ok_or_else(bad)?;
                let hit = <[f32; 4]>::try_from(parts).map_err(|_| bad())?;
                view.hud.get_or_insert_with(HudShot::default).hit = Some(hit);
            }
            other => match other.strip_prefix("--data=") {
                Some(dir) => data = Some(PathBuf::from(dir)),
                None => return Err(format!("unknown argument '{other}'\n{USAGE}")),
            },
        }
    }
    if view.look.is_some() && view.eye.is_none() {
        return Err(format!("--look needs --eye\n{USAGE}"));
    }
    Ok(Mode::LevelScreenshot {
        level: level
            .ok_or_else(|| format!("--screenshot of a level needs --level <name>\n{USAGE}"))?,
        out: out.ok_or_else(|| format!("--screenshot needs an output path\n{USAGE}"))?,
        size,
        data,
        mods,
        view,
    })
}

/// The names of `--mod` (the launch options' rules: a list, or `none` for the plain game).
fn parse_mods(text: &str) -> Result<Vec<String>, String> {
    match parse_launch_options(["--mod".to_owned(), text.to_owned()]) {
        Ok(Parsed::Run(options)) => Ok(options.mods.unwrap_or_default()),
        Ok(_) => Err(format!("invalid --mod '{text}'")),
        Err(e) => Err(e.to_string()),
    }
}

/// Set one number of the shot's HUD (which turns the HUD on).
fn hud_float(
    view: &mut LevelView,
    name: &str,
    text: &str,
    set: impl FnOnce(&mut HudShot, f32),
) -> Result<(), String> {
    let v = text
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("invalid number '{text}' in {name}"))?;
    set(view.hud.get_or_insert_with(HudShot::default), v);
    Ok(())
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let bad = || format!("invalid size '{text}': expected WxH with both positive, e.g. 1280x720");
    let (w, h) = text.split_once('x').ok_or_else(bad)?;
    let (w, h) = (
        w.parse::<u32>().map_err(|_| bad())?,
        h.parse::<u32>().map_err(|_| bad())?,
    );
    if w == 0 || h == 0 {
        return Err(bad());
    }
    Ok((w, h))
}

/// What `--help` adds to the shared launch options.
pub const APP_HELP: &str = concat!(
    "  --forget-data          forget the remembered game folder and choose it again\n",
    "  --gpu-report           print the graphics adapters, features and limits and exit (first argument)\n",
    "  --debug-shots          draw debug marks where shots hit and burst\n",
    "  --combo-weapons        allow a different weapon in each hand (Left Alt, Z)\n",
    "  --chapter NAME         start --level at its chapter NAME (e.g. Boss_Fight_Chapter)\n",
    "  --host [PORT]          host a co-op game of --level\n",
    "  --name NAME            the name the other players see\n",
    "  --password WORD        the password of the co-op game to host or to join\n",
    "  --dedicated            host without playing: no window (needs the game files; type quit to stop);\n",
    "                         --level last goes on where the game of the server was\n",
    "  --vote-level           let the players of a --dedicated game choose the level (!map LEVEL in the chat)\n",
    "  --max-players N        how many can play in the game --host or --dedicated hosts (4 unless the options say otherwise)\n",
    "  --replay FILE          watch a recorded co-op game (Options, Network, Record joined games)\n",
    "  --hot-reload           developer mode: serve loose files of Content, read sounds, weapon timings and shaders again\n",
    "                         when they change\n",
    "  --log-level LEVEL      how much to log: off, error, warn, info (default), debug, trace (RUST_LOG wins)\n",
);

/// Parse the arguments after the program name.
pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Mode, String> {
    let mut args = args.into_iter();
    let Some(first) = args.next() else {
        return Ok(Mode::Window {
            options: LaunchOptions::default(),
            forget_data: false,
            debug_shots: false,
            combo_weapons: false,
            chapter: None,
        });
    };
    match first.as_str() {
        "--screenshot" => {
            let name = args
                .next()
                .ok_or_else(|| format!("--screenshot needs a screen and a path\n{USAGE}"))?;
            let screen = match name.as_str() {
                "main" => Some(ScreenId::Main),
                "single" => Some(ScreenId::SingleContinue),
                "difficulty" => Some(ScreenId::Difficulty),
                "levels" => None,
                "options" => Some(ScreenId::Options),
                "pause" => Some(ScreenId::Pause),
                "pause_host" => Some(ScreenId::PauseHost),
                "pause_server" => Some(ScreenId::PauseServer),
                "pause_server_levels" => Some(ScreenId::PauseServerLevels),
                "about" => Some(ScreenId::About),
                "game_over" => Some(ScreenId::GameOver),
                other => {
                    return Err(format!(
                        "unknown screen '{other}' (expected main, single, difficulty, levels, options, pause, pause_host, pause_server, pause_server_levels, about or game_over)"
                    ));
                }
            };
            let out = PathBuf::from(
                args.next()
                    .ok_or_else(|| format!("--screenshot needs an output path\n{USAGE}"))?,
            );
            let mut size = (1280, 720);
            while let Some(flag) = args.next() {
                match flag.as_str() {
                    "--size" => {
                        size =
                            parse_size(&args.next().ok_or("--size needs a value like 1280x720")?)?;
                    }
                    other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
                }
            }
            Ok(Mode::Screenshot { screen, out, size })
        }
        "--gpu-report" => match args.next() {
            None => Ok(Mode::GpuReport),
            Some(extra) => Err(format!("unexpected argument '{extra}'\n{USAGE}")),
        },
        "--demo-compare" => parse_demo_compare(args),
        "--play-sound" => parse_play_sound(args),
        "--demo-view" => parse_demo_view(args),
        "--smoke-frames" => {
            let value = args
                .next()
                .ok_or_else(|| format!("--smoke-frames needs a count\n{USAGE}"))?;
            let frames: u32 = value
                .parse()
                .map_err(|_| format!("invalid frame count '{value}'"))?;
            if frames == 0 {
                return Err("--smoke-frames must be at least 1".to_string());
            }
            if let Some(extra) = args.next() {
                return Err(format!("unexpected argument '{extra}'\n{USAGE}"));
            }
            Ok(Mode::Smoke { frames })
        }
        _ => {
            let all: Vec<String> = std::iter::once(first).chain(args).collect();
            if all.iter().any(|a| a == "--screenshot") {
                return parse_level_screenshot(all);
            }
            // `--forget-data`, `--debug-shots` and `--combo-weapons` belong to the app alone; everything else is a
            // launch option.
            let forgets = all.iter().filter(|a| *a == "--forget-data").count();
            if forgets > 1 {
                return Err("--forget-data given twice".to_owned());
            }
            let debug_shots = all.iter().any(|a| a == "--debug-shots");
            let combo_weapons = all.iter().any(|a| a == "--combo-weapons");
            // T09-020g: `--chapter NAME` or `--chapter=NAME`.
            let mut chapter = None;
            let mut rest = Vec::with_capacity(all.len());
            let mut words = all.into_iter();
            while let Some(word) = words.next() {
                if word == "--chapter" {
                    let name = words
                        .next()
                        .filter(|n| !n.starts_with("--"))
                        .ok_or_else(|| format!("--chapter needs a chapter name\n{USAGE}"))?;
                    chapter = Some(name);
                } else if let Some(name) = word.strip_prefix("--chapter=") {
                    if name.is_empty() {
                        return Err(format!("--chapter needs a chapter name\n{USAGE}"));
                    }
                    chapter = Some(name.to_string());
                } else {
                    rest.push(word);
                }
            }
            let all = rest
                .into_iter()
                .filter(|a| a != "--forget-data" && a != "--debug-shots" && a != "--combo-weapons");
            match parse_launch_options(all).map_err(|e| e.to_string())? {
                Parsed::Run(options) => Ok(Mode::Window {
                    options: *options,
                    forget_data: forgets == 1,
                    debug_shots,
                    combo_weapons,
                    chapter,
                }),
                Parsed::Help => Ok(Mode::Help),
                Parsed::Version => Ok(Mode::Version),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// T02-030b: any command line is parsed or refused with a message, never a panic. A stable test and not a
    /// libFuzzer target: the parser lives in this crate, which a fuzz binary cannot take without the whole app.
    #[test]
    fn any_command_line_is_parsed_or_refused() {
        use ss2_fuzzkit::mutate::{Rng, mutate, random_bytes};
        let words: &[&str] = &[
            "--screenshot",
            "main",
            "levels",
            "out.png",
            "--size",
            "1280x720",
            "0x0",
            "--level",
            "M01",
            "--data",
            "--data=x",
            "--mod",
            "none",
            "--at",
            "--script",
            "--eye",
            "--look",
            "--shoot",
            "1,2,3",
            "--hud",
            "--health",
            "--armor",
            "--age",
            "--pickup",
            "--netricsa",
            "--netricsa-description",
            "--weapon",
            "--ammo",
            "--lives",
            "--score",
            "--ride-ammo",
            "--freezing",
            "--air",
            "--glare",
            "--sniper-scope",
            "--boss",
            "--timer",
            "45,60",
            "--counter",
            "3,12",
            "--hit",
            "-1,0,0,30",
            "--forget-data",
            "--debug-shots",
            "--combo-weapons",
            "--chapter",
            "--chapter=a",
            "--gpu-report",
            "--demo-compare",
            "--play-sound",
            "--demo-view",
            "--chase",
            "--out",
            "--smoke-frames",
            "0",
            "7",
            "-1",
            "nan",
            "inf",
            "4294967296",
            "--connect",
            "--listen",
            "--set",
            "a=b",
            "--help",
            "--version",
            "--",
            "-",
            "",
        ];
        let mut rng = Rng::new(0x02_030B);
        let mut refused = 0;
        for _ in 0..20_000 {
            let args: Vec<String> = (0..rng.below(9))
                .map(|_| match rng.below(8) {
                    0 => {
                        let len = rng.below(24);
                        String::from_utf8_lossy(&random_bytes(&mut rng, len)).into_owned()
                    }
                    1 => {
                        let mut word = words[rng.below(words.len())].as_bytes().to_vec();
                        mutate(&mut rng, &mut word, 2, 64);
                        String::from_utf8_lossy(&word).into_owned()
                    }
                    _ => words[rng.below(words.len())].to_owned(),
                })
                .collect();
            if let Err(message) = super::parse_args(args.clone()) {
                assert!(!message.is_empty(), "{args:?}");
                refused += 1;
            }
        }
        assert!(refused > 0);
    }

    use super::*;
    use ss2_ui::ScreenId;
    use std::path::PathBuf;

    fn parse(args: &[&str]) -> Result<Mode, String> {
        parse_args(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn no_args_is_window() {
        assert_eq!(
            parse(&[]),
            Ok(Mode::Window {
                options: LaunchOptions::default(),
                forget_data: false,
                debug_shots: false,
                combo_weapons: false,
                chapter: None
            })
        );
    }

    /// T09-020g: `--chapter` belongs to the app and goes with `--level`.
    #[test]
    fn chapter_names_the_chapter_to_start_at() {
        for args in [
            &["--level", "7_7_mental", "--chapter", "Boss_Fight_Chapter"][..],
            &["--chapter=Boss_Fight_Chapter", "--level", "7_7_mental"][..],
        ] {
            let Ok(Mode::Window {
                options, chapter, ..
            }) = parse(args)
            else {
                panic!("{args:?} is a window");
            };
            assert_eq!(options.level.as_deref(), Some("7_7_mental"));
            assert_eq!(chapter.as_deref(), Some("Boss_Fight_Chapter"));
        }
        assert!(parse(&["--chapter"]).is_err());
        assert!(parse(&["--chapter", "--level", "x"]).is_err());
        assert!(parse(&["--chapter="]).is_err());
    }

    #[test]
    fn forget_data_goes_with_the_launch_options_once() {
        let Ok(Mode::Window {
            options,
            forget_data,
            ..
        }) = parse(&["--portable", "--forget-data", "--data", "C:/SS2"])
        else {
            panic!("expected a window mode");
        };
        assert!(forget_data && options.portable);
        assert_eq!(options.data_dir, Some(PathBuf::from("C:/SS2")));
        let Ok(Mode::Window { forget_data, .. }) = parse(&["--portable"]) else {
            panic!("expected a window mode");
        };
        assert!(!forget_data);
        let e = parse(&["--forget-data", "--forget-data"]).unwrap_err();
        assert!(e.contains("twice"), "{e}");
    }

    #[test]
    fn debug_shots_is_off_unless_asked_for() {
        let on = |args: &[&str]| match parse(args) {
            Ok(Mode::Window { debug_shots, .. }) => debug_shots,
            other => panic!("expected a window mode, got {other:?}"),
        };
        assert!(!on(&[]));
        assert!(!on(&["--portable"]));
        assert!(on(&["--portable", "--debug-shots", "--data", "C:/SS2"]));
    }

    #[test]
    fn launch_options_open_the_window_with_those_options() {
        let Ok(Mode::Window { options: o, .. }) =
            parse(&["--level", "1_1_jungle", "--data=C:/SS2", "--portable"])
        else {
            panic!("expected a window mode");
        };
        assert_eq!(o.level.as_deref(), Some("1_1_jungle"));
        assert_eq!(o.data_dir, Some(PathBuf::from("C:/SS2")));
        assert!(o.portable);
        let Ok(Mode::Window { options: o, .. }) = parse(&["--connect", "example.org:27960"]) else {
            panic!("expected a window mode");
        };
        assert_eq!(o.connect.as_deref(), Some("example.org:27960"));
        assert!(parse(&["--listen"]).is_ok());
    }

    #[test]
    fn a_level_screenshot_takes_its_flags_in_any_order() {
        assert_eq!(
            parse(&["--level", "dm_dockingbay", "--screenshot", "out/d.png"]),
            Ok(Mode::LevelScreenshot {
                level: "dm_dockingbay".into(),
                out: PathBuf::from("out/d.png"),
                size: (1280, 720),
                data: None,
                mods: None,
                view: LevelView::default(),
            })
        );
        assert_eq!(
            parse(&[
                "--data=C:/SS2",
                "--size",
                "640x360",
                "--screenshot",
                "a.png",
                "--level",
                "1_1_jungle"
            ]),
            Ok(Mode::LevelScreenshot {
                level: "1_1_jungle".into(),
                out: PathBuf::from("a.png"),
                size: (640, 360),
                data: Some(PathBuf::from("C:/SS2")),
                mods: None,
                view: LevelView::default(),
            })
        );
        assert_eq!(
            parse(&[
                "--level",
                "2_4_woodstock",
                "--screenshot",
                "w.png",
                "--at",
                "2.5",
                "--script",
                "4",
                "--no-clips",
                "--no-particles",
                "--eye",
                "1,2,3",
                "--look",
                "4,5,6"
            ]),
            Ok(Mode::LevelScreenshot {
                level: "2_4_woodstock".into(),
                out: PathBuf::from("w.png"),
                size: (1280, 720),
                data: None,
                mods: None,
                view: LevelView {
                    at: 2.5,
                    script: 4.0,
                    no_clips: true,
                    no_particles: true,
                    eye: Some([1.0, 2.0, 3.0]),
                    look: Some([4.0, 5.0, 6.0]),
                    shoot: None,
                    hud: None,
                },
            })
        );
        assert!(parse(&["--level", "x", "--screenshot", "a.png", "--look", "1,2,3"]).is_err());
        assert!(parse(&["--level", "x", "--screenshot", "a.png", "--at", "-1"]).is_err());
        assert!(parse(&["--level", "x", "--screenshot", "a.png", "--script", "-1"]).is_err());
        assert!(parse(&["--level", "x", "--screenshot", "a.png", "--eye", "1,2"]).is_err());
        assert!(parse(&["--level", "x", "--screenshot"]).is_err(), "no path");
        assert!(
            parse(&["--data", "C:/x", "--screenshot", "a.png"]).is_err(),
            "no level"
        );
        assert!(parse(&["--level", "x", "--screenshot", "a.png", "--fly"]).is_err());
        assert!(parse(&["--level", "x", "--screenshot", "a.png", "--size", "0x9"]).is_err());
    }

    #[test]
    fn help_and_version_have_their_own_modes() {
        assert_eq!(parse(&["--help"]), Ok(Mode::Help));
        assert_eq!(parse(&["-V"]), Ok(Mode::Version));
    }

    #[test]
    fn bad_launch_options_are_errors_with_the_reason() {
        let e = parse(&["--connect", "h", "--listen"]).unwrap_err();
        assert!(e.contains("--connect") && e.contains("--listen"), "{e}");
        assert!(parse(&["--data"]).unwrap_err().contains("--data"));
        assert!(parse(&["--bind", "x"]).unwrap_err().contains("--bind"));
    }

    #[test]
    fn screenshot_main_with_default_size() {
        assert_eq!(
            parse(&["--screenshot", "main", "out.png"]),
            Ok(Mode::Screenshot {
                screen: Some(ScreenId::Main),
                out: PathBuf::from("out.png"),
                size: (1280, 720)
            })
        );
    }

    #[test]
    fn screenshot_about_is_a_known_screen_and_unknown_ones_list_the_choices() {
        assert_eq!(
            parse(&["--screenshot", "about", "a.png"]),
            Ok(Mode::Screenshot {
                screen: Some(ScreenId::About),
                out: PathBuf::from("a.png"),
                size: (1280, 720)
            })
        );
        let err = parse(&["--screenshot", "credits", "a.png"]).unwrap_err();
        assert!(err.contains("about"), "{err}");
    }

    #[test]
    fn screenshot_with_custom_size() {
        assert_eq!(
            parse(&["--screenshot", "options", "o.png", "--size", "800x600"]),
            Ok(Mode::Screenshot {
                screen: Some(ScreenId::Options),
                out: PathBuf::from("o.png"),
                size: (800, 600)
            })
        );
    }

    #[test]
    fn screenshot_rejects_zero_and_garbage_sizes() {
        assert!(parse(&["--screenshot", "main", "o.png", "--size", "0x0"]).is_err());
        assert!(parse(&["--screenshot", "main", "o.png", "--size", "abc"]).is_err());
        assert!(parse(&["--screenshot", "main", "o.png", "--size"]).is_err());
    }

    #[test]
    fn screenshot_missing_path_is_error() {
        assert!(parse(&["--screenshot", "main"]).is_err());
        assert!(parse(&["--screenshot"]).is_err());
    }

    #[test]
    fn screenshot_unknown_screen_is_error() {
        let e = parse(&["--screenshot", "nope", "o.png"]).unwrap_err();
        assert!(e.contains("nope"), "{e}");
    }

    #[test]
    fn smoke_frames_parses_and_rejects_zero() {
        assert_eq!(
            parse(&["--smoke-frames", "30"]),
            Ok(Mode::Smoke { frames: 30 })
        );
        assert_eq!(parse(&["--gpu-report"]), Ok(Mode::GpuReport));
        assert!(parse(&["--gpu-report", "x"]).is_err());
        assert!(parse(&["--smoke-frames", "0"]).is_err());
        assert!(parse(&["--smoke-frames", "x"]).is_err());
    }

    #[test]
    fn unknown_flag_is_error() {
        assert!(parse(&["--bogus"]).is_err());
    }
    #[test]
    fn play_sound_parses_its_options() {
        assert_eq!(
            parse(&["--play-sound", "Sounds/a.wav"]).unwrap(),
            Mode::PlaySound(crate::audio_out::PlaySound {
                path: "Sounds/a.wav".into(),
                data: None,
                capture: None,
                volume: 1.0,
            })
        );
        assert_eq!(
            parse(&[
                "--play-sound",
                "a.ogg",
                "--volume",
                "0.5",
                "--capture",
                "o.wav",
                "--data=g"
            ])
            .unwrap(),
            Mode::PlaySound(crate::audio_out::PlaySound {
                path: "a.ogg".into(),
                data: Some(PathBuf::from("g")),
                capture: Some(PathBuf::from("o.wav")),
                volume: 0.5,
            })
        );
        assert!(parse(&["--play-sound"]).is_err(), "no path");
        assert!(parse(&["--play-sound", "a.wav", "--volume", "2"]).is_err());
        assert!(parse(&["--play-sound", "a.wav", "--volume", "x"]).is_err());
        assert!(parse(&["--play-sound", "a.wav", "--capture"]).is_err());
        assert!(parse(&["--play-sound", "a.wav", "--loud"]).is_err());
    }

    #[test]
    fn demo_compare_parses_its_options() {
        assert_eq!(
            parse(&["--demo-compare", "d.dem", "--out", "o", "--data=g"]).unwrap(),
            Mode::DemoCompare {
                demo: PathBuf::from("d.dem"),
                out: Some(PathBuf::from("o")),
                data: Some(PathBuf::from("g")),
            }
        );
        assert!(parse(&["--demo-compare"]).is_err());
        assert!(parse(&["--demo-compare", "d.dem", "--size", "1x1"]).is_err());
    }

    #[test]
    fn demo_view_parses_its_options() {
        let Ok(Mode::DemoView(a)) = parse(&[
            "--demo-view",
            "d.dem",
            "--at",
            "3,12.5",
            "--screenshot",
            "o.png",
            "--size",
            "640x360",
            "--chase",
            "4",
            "--data=g",
        ]) else {
            panic!("expected the demo view mode");
        };
        assert_eq!(a.demo, PathBuf::from("d.dem"));
        assert_eq!(a.at, vec![3.0, 12.5]);
        assert_eq!(a.screenshot, Some(PathBuf::from("o.png")));
        assert_eq!(a.size, (640, 360));
        assert_eq!(a.chase, 4.0);
        assert_eq!(a.data, Some(PathBuf::from("g")));
    }

    #[test]
    fn demo_view_rejects_bad_values() {
        assert!(parse(&["--demo-view"]).is_err());
        assert!(parse(&["--demo-view", "d.dem", "--at", "x"]).is_err());
        assert!(parse(&["--demo-view", "d.dem", "--at", "-1"]).is_err());
        assert!(parse(&["--demo-view", "d.dem", "--at", "1,,2"]).is_err());
        assert!(parse(&["--demo-view", "d.dem", "--chase", "-3"]).is_err());
        assert!(parse(&["--demo-view", "d.dem", "--frames", "0"]).is_err());
        assert!(parse(&["--demo-view", "d.dem", "--bogus"]).is_err());
        let Ok(Mode::DemoView(a)) = parse(&["--demo-view", "d.dem"]) else {
            panic!("a bare demo opens the window");
        };
        assert!(a.screenshot.is_none() && a.at.is_empty() && a.size == (1280, 720));
    }
}
