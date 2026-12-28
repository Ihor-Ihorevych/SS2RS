//! What a level starts with (roadmap T09-864): each level is loaded by the app and left alone with
//! a player who stands where it starts, and every change its scripts make is told with its second:
//! what is hidden, broken, removed or shown, the doors, force fields, movers and portals, who
//! appears, and the events the scripts were given. With `SS2_LOG` naming `ss2_game::macros` the
//! scripts' own actions stand between them. It judges nothing: somebody reads it beside the level's
//! scripts, and looks for what cannot be meant. How to start it: `docs/SCENARIOS.md`. Needs the
//! game data; what it prints is game content and stays out of the repository.

use super::*;
use ss2_sim::World;
use std::collections::BTreeMap;

/// Frames between two looks at the level.
const EVERY: u64 = 6;

/// The state of everything that a script can change, by entity: only what is not as nothing had
/// happened to it is in it.
pub(super) type States = BTreeMap<EntityId, String>;

pub(super) fn states(d: &Driver) -> States {
    let g = d.session().gameplay();
    let mut out = States::new();
    let mut add = |id: EntityId, text: String| {
        let all = out.entry(id).or_default();
        if !all.is_empty() {
            all.push_str(", ");
        }
        all.push_str(&text);
    };
    for id in g.model().entities() {
        if g.is_hidden(id) {
            add(id, "hidden".into());
        }
        if g.barrier_enabled(id).or(g.force_field_enabled(id)) == Some(true) {
            add(id, "barrier up".into());
        }
        if g.portal_active(id) {
            add(id, "portal up".into());
        }
    }
    for (id, door) in g.doors() {
        let locked = if door.locked { " locked" } else { "" };
        add(id, format!("door {:?}{locked}", door.state));
    }
    for (id, mover) in g.movers() {
        add(id, format!("mover {:?} clip {:?}", mover.state, mover.clip));
    }
    for broken in g.static_breakables().filter(|b| b.phase() > 0) {
        add(broken.entity, format!("{} phases gone", broken.phase()));
    }
    for puppet in g.alive_puppets().filter(|p| p.present()) {
        let kind = puppet.params_path.as_deref().unwrap_or("?");
        add(puppet.entity, format!("{:?} {kind}", puppet.alignment));
    }
    out
}

/// What `id` is called, its class and how far it is from the player.
pub(super) fn what(d: &Driver, id: EntityId) -> String {
    let g = d.session().gameplay();
    let class = g
        .model()
        .world()
        .class_of(id)
        .ok()
        .and_then(|c| g.model().world().registry().class_name(c))
        .unwrap_or("gone");
    let place = g.entity_position(id).map_or_else(String::new, |at| {
        let far = at.distance(d.session().feet());
        format!(" at {at:.0}, {far:.0} m off")
    });
    let name = g.entity_name(id).unwrap_or("?");
    format!("{name}#{} ({class}{place})", id.index())
}

fn tell(d: &Driver, before: &States, now: &States) {
    let t = d.time();
    for (&id, state) in now {
        let old = before.get(&id).map_or("-", String::as_str);
        if old != state {
            eprintln!("STARTS t={t:.1} {}: {old} -> {state}", what(d, id));
        }
    }
    for (&id, old) in before.iter().filter(|(id, _)| !now.contains_key(id)) {
        eprintln!("STARTS t={t:.1} {}: {old} -> -", what(d, id));
    }
}

/// Leave the player where `level` (or its `chapter`) starts for `seconds`; the later chapters.
fn stand(level: &str, chapter: Option<&str>, seconds: f32) -> Vec<String> {
    let name = chapter.map_or_else(|| level.to_owned(), |c| format!("{level}/{c}"));
    eprintln!("STARTS ==== {name}");
    let mut d = Driver::start_at(level, chapter).expect("game data");
    d.refill_to_the_most();
    let start = d.session().feet();
    eprintln!("STARTS player at {start:.1}");
    let mut before = states(&d);
    // What the level file and the scripts' first step left: the people are only counted.
    tell(&d, &States::new(), &before);
    let mut told = 0;
    while d.time() < seconds && d.frame() && d.on_level() {
        for (t, event) in &d.events[told..] {
            eprintln!("STARTS t={t:.1} event {event}");
        }
        told = d.events.len();
        if d.frames.is_multiple_of(EVERY) {
            let now = states(&d);
            tell(&d, &before, &now);
            before = now;
        }
    }
    eprintln!("STARTS played {:.1} s", d.time());
    if d.playing().is_none() {
        return Vec::new();
    }
    let s = d.session();
    eprintln!(
        "STARTS player now at {:.1}, {} deaths",
        s.feet(),
        s.deaths()
    );
    let g = s.gameplay();
    let current = g.current_chapter().and_then(|c| g.entity_name(c));
    eprintln!("STARTS chapter {current:?}");
    eprintln!("STARTS unsupported {}", d.unsupported().replace('\n', "; "));
    eprintln!("STARTS calls on groups {:?}", g.macros().group_calls());
    eprintln!("STARTS programs {:?}", g.macro_load_report());
    eprintln!("STARTS clips {:?}", g.animation_report());
    let awaited: Vec<String> = g
        .macros()
        .awaited_events()
        .into_iter()
        .map(|(id, event)| format!("{event}@{}", g.entity_name(id).unwrap_or("?")))
        .collect();
    eprintln!("STARTS awaited {}", awaited.join(" "));
    g.chapter_chain()
        .into_iter()
        .skip(1)
        .filter_map(|id| g.entity_name(id).map(str::to_owned))
        .collect()
}

/// `SS2_STARTS_LEVEL` names levels (commas) or `all`; `SS2_STARTS_PART=i/n` takes every n-th of them;
/// `SS2_STARTS_SECONDS` and `SS2_STARTS_CHAPTER_SECONDS` say how long (0 leaves the chapters out).
#[test]
fn what_a_level_starts_with() {
    let (Ok(dir), Ok(asked)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_STARTS_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let number = |key: &str, or: f32| {
        let given = std::env::var(key).ok();
        given.and_then(|v| v.parse().ok()).unwrap_or(or)
    };
    let seconds = number("SS2_STARTS_SECONDS", 60.0);
    let chapter_seconds = number("SS2_STARTS_CHAPTER_SECONDS", 0.0);
    for level in super::sweep::asked_levels(&dir, &asked, "SS2_STARTS_PART") {
        let chapters = stand(&level, None, seconds);
        if chapter_seconds > 0.0 {
            for chapter in &chapters {
                stand(&level, Some(chapter), chapter_seconds);
            }
        }
    }
}
