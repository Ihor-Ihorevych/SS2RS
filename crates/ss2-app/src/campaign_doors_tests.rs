//! Every door of every level, walked at from both sides in a real play session (roadmap T07-099). Each level is
//! loaded as the app does with no window; for each door the tool tells what the door is (its place, whether it is
//! locked at the start, which sides detect and how big the box is, which scripts call `Open`, `Unlock` and the like
//! on it) and then puts the player 3 m before the door on each side, lets him settle, and has him walk at the door
//! for a few seconds: did it open, did he come through. One line per door: `opens`, `opens from one side`,
//! `passes shut` (nothing stops him), `opens once <script> has run`, `by script only` (no detection box), `never`.
//! It judges little: somebody reads it. How to start it: `docs/SCENARIOS.md`. Needs the game data; what it prints is
//! game content and stays out of the repository.

use super::*;
use ss2_game::entities::{GameplayWorld, player_entity_id};
use ss2_game::mechanisms::DoorState;
use ss2_game::player_hull::PlayerHull;
use ss2_game::triggers::{AreaShape, Toucher};
use std::collections::BTreeSet;

/// How far before the door the player is put, metres.
const BEFORE: f32 = 3.0;
/// Seconds of settling after the player is put down.
const SETTLE: f32 = 0.5;

fn at(p: Vec3) -> String {
    format!("({:.1}, {:.1}, {:.1})", p.x, p.y, p.z)
}

/// What the scripts call on door `id`: `(action, function)` pairs, from the programs whose variables name it.
fn script_calls(texts: &[ss2_game::macros::ProgramText], id: EntityId) -> Vec<(String, String)> {
    let mut out: BTreeSet<(String, String)> = BTreeSet::new();
    for (function, vars, text) in texts {
        let names: BTreeSet<&str> = vars
            .iter()
            .filter(|(_, e)| *e == id)
            .map(|(n, _)| n.as_str())
            .collect();
        if names.is_empty() {
            continue;
        }
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let mut any = false;
        for name in &names {
            let quoted = format!("\"{name}\",");
            for (i, line) in lines.iter().enumerate() {
                if *line == quoted {
                    for next in lines.iter().skip(i + 1).take(3) {
                        if let Some(action) = next.strip_prefix("name: \"") {
                            out.insert((
                                action.trim_end_matches("\",").to_owned(),
                                function.clone(),
                            ));
                            any = true;
                        }
                    }
                }
            }
        }
        if !any {
            out.insert(("(named)".to_owned(), function.clone()));
        }
    }
    out.into_iter().collect()
}

/// Everything about a door that is read before anybody walks at it.
struct Door {
    id: EntityId,
    name: String,
    model: String,
    position: Vec3,
    centre: Vec3,
    /// The door's own forward axis in the level plane.
    axis: Vec3,
    low_y: f32,
    locked: bool,
    players_only: bool,
    hulls: usize,
    /// The detection box: its centre's offset along [`Self::axis`] from [`Self::centre`] and its full size.
    detect: Option<(f32, Vec3)>,
    calls: Vec<(String, String)>,
    /// The names the scripts know it by.
    vars: BTreeSet<String>,
}

fn doors_of(g: &GameplayWorld) -> Vec<Door> {
    let texts = g.macros().program_texts();
    let mut out = Vec::new();
    for (id, runtime) in g.doors() {
        let Some(placed) = g.door_placement(id) else {
            continue;
        };
        let hulls = g.door_hulls(id);
        let (centre, low_y) = if hulls.is_empty() {
            (placed.position, placed.position.y)
        } else {
            let sum = hulls.iter().fold(Vec3::ZERO, |a, h| a + h.position);
            let low = hulls
                .iter()
                .map(|h| h.position.y)
                .fold(f32::INFINITY, f32::min);
            (sum / hulls.len() as f32, low)
        };
        let axis = placed
            .model_transform
            .transform_vector3(Vec3::Z)
            .with_y(0.0)
            .normalize_or_zero();
        let area = g
            .trigger_areas()
            .find(|(a, _)| *a == id)
            .map(|(_, a)| a.clone());
        let detect = area.map(|a| {
            let size = match a.shape {
                AreaShape::Box { half_extents, .. } => half_extents * 2.0,
                _ => Vec3::splat(a.radius * 2.0),
            };
            ((a.position - centre).dot(axis), size)
        });
        out.push(Door {
            id,
            name: g.entity_name(id).unwrap_or("?").to_owned(),
            model: placed.model_path.clone().unwrap_or_default(),
            position: placed.position,
            centre,
            axis,
            low_y,
            locked: runtime.locked,
            players_only: runtime.players_only,
            hulls: hulls.len(),
            detect,
            calls: script_calls(&texts, id),
            vars: texts
                .iter()
                .flat_map(|(_, vars, _)| vars.iter())
                .filter(|(_, e)| *e == id)
                .map(|(n, _)| n.clone())
                .collect(),
        });
    }
    out.sort_by(|a, b| {
        (a.position.x, a.position.z)
            .partial_cmp(&(b.position.x, b.position.z))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// What happened when the player walked at a door from one side.
struct Walk {
    /// Whether the place he was put at had a floor (he stood within a metre of where he was put).
    stood: bool,
    opened: bool,
    /// Whether his body was ever in the detection box.
    in_box: bool,
    through: bool,
    /// How far he got along the axis at the end, metres from the door's middle (negative: still before it).
    ended: f32,
}

fn walk_at(d: &mut Driver, door: &Door, side: f32, seconds: f32) -> Walk {
    // The floor before the door: down from half a metre over the middle of the door's hulls, at 3 m, else nearer or further.
    let mut floor = None;
    let mut start = door.centre;
    for before in [BEFORE, 2.0, 4.0, 1.5] {
        start = door.centre - door.axis * (before * side);
        let above = Vec3::new(start.x, door.centre.y.max(door.low_y + 1.0) + 0.5, start.z);
        floor = Ray::new(above, Vec3::NEG_Y).and_then(|ray| {
            let filter = QueryFilter {
                mask: Layers::PLATFORM,
                ..QueryFilter::default()
            };
            d.session()
                .collision_world()
                .raycast(&ray, 8.0, &filter)
                .filter(|h| h.normal.y > 0.6)
                .map(|h| above.y - h.distance)
        });
        if floor.is_some() {
            break;
        }
    }
    let feet = Vec3::new(start.x, floor.unwrap_or(door.low_y) + 0.1, start.z);
    d.teleport(feet);
    let end = d.time() + SETTLE;
    while d.time() < end && d.frame() {}
    let put = d.session().feet();
    let stood = floor.is_some()
        && put.y > feet.y - 0.6
        && Vec3::new(put.x - feet.x, 0.0, put.z - feet.z).length() < 1.0;
    let along = |p: Vec3| (p - door.centre).dot(door.axis) * side;
    let mut opened = false;
    let mut in_box = false;
    let area = d
        .session()
        .gameplay()
        .trigger_areas()
        .find(|(a, _)| *a == door.id)
        .map(|(_, a)| a.clone());
    let target = Vec3::new(door.centre.x, 0.0, door.centre.z);
    let end = d.time() + seconds;
    let mut best = along(put);
    while d.time() < end && d.on_level() {
        let eye = d.session().camera().position;
        d.playing_mut()
            .session
            .look_at(Vec3::new(target.x, eye.y, target.z));
        d.set_walking(true);
        if !d.frame() {
            break;
        }
        let state = d.session().gameplay().door(door.id).map(|x| x.state);
        opened |= matches!(state, Some(DoorState::Open | DoorState::Opening));
        let feet = d.session().feet();
        best = best.max(along(feet));
        if let Some(area) = &area {
            in_box |= area.touches(&Toucher::player(
                player_entity_id(0),
                &PlayerHull::standing(feet),
            ));
        }
    }
    let ended = along(d.session().feet());
    if d.on_level() {
        d.set_walking(false);
    }
    Walk {
        stood,
        opened,
        in_box,
        through: best > 0.4,
        ended: best.max(ended),
    }
}

fn side_text(w: &Walk) -> String {
    format!(
        "{}{}{}{} {:+.1} m",
        if w.stood { "" } else { "NO FLOOR " },
        if w.in_box { "in the box, " } else { "" },
        if w.opened { "opened" } else { "shut" },
        if w.through {
            ", through"
        } else {
            ", not through"
        },
        w.ended
    )
}

/// `SS2_DOORS_LEVEL` names levels (commas) or `all`; `SS2_DOORS_PART=i/n` takes every n-th; `SS2_DOORS_ONLY` a door's name.
#[test]
fn every_door_opens() {
    let (Ok(dir), Ok(asked)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_DOORS_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let seconds: f32 = std::env::var("SS2_DOORS_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3.0);
    let only = std::env::var("SS2_DOORS_ONLY").ok();
    let chapter = std::env::var("SS2_DOORS_CHAPTER").ok();
    for level in super::sweep::asked_levels(&dir, &asked, "SS2_DOORS_PART") {
        let began = Instant::now();
        let mut d = Driver::start_at(&level, chapter.as_deref()).expect("game data");
        d.refill_to_the_most();
        d.solid_doors();
        // The scripts boot and bind their variables.
        for _ in 0..60 {
            d.frame();
        }
        let doors = doors_of(d.session().gameplay());
        eprintln!("DOORS ==== {level}: {} doors", doors.len());
        let mut tally: BTreeSet<String> = BTreeSet::new();
        for door in &doors {
            if only.as_ref().is_some_and(|o| *o != door.name) {
                continue;
            }
            let detects = match door.detect {
                Some((off, size)) => format!(
                    "detects a {:.1} x {:.1} x {:.1} box {:+.1} m along its axis",
                    size.x, size.y, size.z, off
                ),
                None => "has no detection box".to_owned(),
            };
            let calls: Vec<String> = door
                .calls
                .iter()
                .map(|(a, f)| format!("{a} by {f}"))
                .collect();
            let model = door.model.rsplit('/').next().unwrap_or("").to_owned();
            // The side the axis points to is "+", the other "-".
            let plus = walk_at(&mut d, door, 1.0, seconds);
            // Let it shut again before the other side, or say that it did not.
            let until = d.time() + 8.0;
            while d.time() < until
                && d.on_level()
                && d.session()
                    .gameplay()
                    .door(door.id)
                    .is_some_and(|x| x.state != DoorState::Closed)
                && d.frame()
            {}
            let stays = d
                .session()
                .gameplay()
                .door(door.id)
                .is_some_and(|x| x.state != DoorState::Closed);
            let minus = walk_at(&mut d, door, -1.0, seconds);
            let ever = plus.opened || minus.opened;
            let ways = [plus.through, minus.through];
            let verdict = if !(plus.stood && minus.stood) {
                "NO FLOOR on a side: try by hand".to_owned()
            } else if ways == [true, true] && ever {
                "opens".to_owned()
            } else if ways == [true, true] {
                "passes shut".to_owned()
            } else if ways != [false, false] && ever {
                format!(
                    "opens from one side ({} only)",
                    if plus.through { "+" } else { "-" }
                )
            } else if ways != [false, false] {
                "passes shut from one side".to_owned()
            } else if door
                .calls
                .iter()
                .any(|(a, _)| matches!(a.as_str(), "Open" | "Unlock" | "AssureOpened"))
            {
                let who: Vec<&str> = door
                    .calls
                    .iter()
                    .filter(|(a, _)| matches!(a.as_str(), "Open" | "Unlock" | "AssureOpened"))
                    .map(|(a, f)| if a == f { a.as_str() } else { f.as_str() })
                    .collect();
                format!("opens once a script has run: {who:?}")
            } else if door.calls.is_empty() {
                "never".to_owned()
            } else {
                "never (scripts only lock or name it)".to_owned()
            };
            tally.insert(verdict.clone());
            eprintln!(
                "DOOR {level} {} #{} {model} at {}: {} {}, {}; {} hulls; {}; [+ {}] [- {}]; scripts: {}{}; => {verdict}",
                door.name,
                door.id.index(),
                at(door.position),
                if door.locked {
                    "locked at start"
                } else {
                    "unlocked"
                },
                if door.players_only {
                    "players only"
                } else {
                    "anything"
                },
                detects,
                door.hulls,
                if stays {
                    "stays open after the first walk"
                } else {
                    "shut again"
                },
                side_text(&plus),
                side_text(&minus),
                if calls.is_empty() {
                    "none".to_owned()
                } else {
                    calls.join("; ")
                },
                if door.vars.is_empty() {
                    String::new()
                } else {
                    format!(" (as {:?})", door.vars)
                },
            );
        }
        eprintln!(
            "DOORS DONE {level}: {} doors {tally:?} in {:.0} s",
            doors.len(),
            began.elapsed().as_secs_f32()
        );
    }
}
