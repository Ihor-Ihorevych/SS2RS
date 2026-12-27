//! The two level ends no run had ever reached (T09-710): the last fight and the way out of `1_6_inside_temple`, and the game room of
//! `3_3_chaolin_chambers`. The generic bot (`auto`) is lost in both, so each is played here step by step as the level's scripts want it,
//! from the start of the last chapters but one.
//!
//! Data-gated and by hand: `cargo test --release -p ss2-app --lib -- --ignored --nocapture the_end_of_`.

use super::auto::floor_below;
use super::city::{City, navigation};
use super::*;

fn play(level: &str, chapter: &str) -> City {
    let d = Driver::start_at(level, Some(chapter)).expect("game data");
    let mut c = City {
        d,
        nav: navigation(level),
        side: false,
    };
    c.d.wait(3.0);
    c
}

/// Say it with the time of the level.
fn say(c: &City, what: &str) {
    eprintln!(
        "  t={:.0} {what}, feet {}",
        c.d.time(),
        c.d.session().feet()
    );
}

/// Go to `to` on foot; put there when the walk does not get him there, and say so.
fn go(c: &mut City, what: &str, to: Vec3, reach: f32) {
    let walked = c.travel(to, reach, 60.0);
    // Under it or over it is not there.
    if !c.d.on_level() || walked && (c.d.session().feet().y - to.y).abs() < 3.0 {
        return;
    }
    say(c, &format!("NOT WALKED: {what} at {to}"));
    c.d.teleport(to);
    c.d.wait(0.5);
}

/// Up onto the first of `tops` with a jump, and from there from one to the next: each but the last has a jump pad that throws him straight up,
/// and he steers in the air. Whether `event` came. The room of `3_3`: eleven columns stop 3.6 m over the floor, out of his reach, and one
/// 1.1 m. They are 20 m apart and a throw carries him 16 m at a run (sprinting is off unless the player allows it), so he bounces on a pad
/// until he stands at its far side, and flies on from there.
fn over_the_pads(c: &mut City, tops: &[Vec3], event: &str) -> bool {
    let flat = |a: Vec3, b: Vec3| Vec3::new(a.x - b.x, 0.0, a.z - b.z).length();
    let jump = c.d.key_for(crate::controls::JUMP);
    for round in 1..=6 {
        c.travel(tops[0], 6.0, 40.0);
        let (mut goal, mut on, mut low) = (tops[0], None, c.d.session().feet());
        let mut end = c.d.time() + 12.0;
        let mut up = false;
        while c.d.time() < end && !c.d.seen(event) {
            c.d.key(jump, on.is_none());
            if c.d.walk_to(goal, 0.2, 0.05) {
                c.d.frame();
            }
            let feet = c.d.session().feet();
            let was = std::mem::replace(&mut up, feet.y > tops[0].y + 5.0);
            if !up {
                low = feet;
            } else if !was {
                // Thrown: by the pad he was over last.
                let here = (0..tops.len() - 1)
                    .min_by(|a, b| flat(tops[*a], low).total_cmp(&flat(tops[*b], low)))
                    .expect("a pad");
                let next = tops[here + 1];
                let ahead = (next - tops[here]).normalize_or_zero();
                let far = flat(low, next) > 18.6;
                goal = if far { tops[here] + ahead * 1.8 } else { next };
                on = Some(here);
                end = c.d.time() + 6.0;
                let to = if far { "its far side" } else { "the next" };
                say(
                    c,
                    &format!(
                        "round {round}: thrown by pad {} at {low}, to {to}",
                        here + 1
                    ),
                );
            }
        }
        c.d.key(jump, false);
        if c.d.seen(event) {
            say(c, "got it");
            return true;
        }
        say(c, &format!("round {round}: fell off on the way to {goal}"));
    }
    false
}

/// Where the things called `name` are whose `event` a script waits for right now. Several entities of a level share a name; the one that
/// matters is the one that is waited for.
#[track_caller]
fn awaited(c: &City, event: &str, name: &str) -> Vec<Vec3> {
    let g = c.d.session().gameplay();
    let events = g.macros().awaited_events();
    let named = |e: &EntityId| g.entity_name(*e).unwrap_or("?").to_owned();
    let found: Vec<Vec3> = events
        .iter()
        .filter(|(e, n)| n == event && named(e) == name)
        .filter_map(|(e, _)| g.entity_position(*e))
        .collect();
    assert!(
        !found.is_empty(),
        "nothing waits for {event}@{name}, but for {:#?}",
        events
            .iter()
            .map(|(e, n)| format!("{n}@{} {:?}", named(e), g.entity_position(*e)))
            .collect::<Vec<_>>()
    );
    found
}

/// The area some script waits for him to enter that is nearest to the entity `name`.
#[track_caller]
fn area_near(c: &City, name: &str) -> Vec3 {
    let (to, g) = (c.d.place(name), c.d.session().gameplay());
    let events = g.macros().awaited_events();
    let areas = events.iter().filter(|(_, n)| n == "Activated");
    areas
        .filter_map(|(e, _)| g.entity_position(*e))
        .min_by(|a, b| a.distance(to).total_cmp(&b.distance(to)))
        .expect("an area")
}

/// Shoot whoever is there until nobody has come for `quiet` seconds.
fn fight(c: &mut City, what: &str, quiet: f32, seconds: f32) {
    let (end, mut last) = (c.d.time() + seconds, c.d.time());
    let (mut shot, mut put) = (0, 0);
    while c.d.on_level() && c.d.time() - last < quiet {
        assert!(
            c.d.time() < end,
            "{what} does not end; {:#?}\n{}",
            c.d.enemies()
                .iter()
                .map(|e| who(c, e.0))
                .collect::<Vec<_>>(),
            c.d.unsupported()
        );
        c.d.arm();
        let Some(&(id, at)) = c.near_enemies(1000.0).first() else {
            c.d.wait(0.5);
            continue;
        };
        last = c.d.time();
        shot += 1;
        if c.shoot(id) {
            continue;
        }
        // Not from here: nearer on foot, then under it, then anywhere it can be shot from.
        let beside = c.nav.floor_within(at.x, at.z, at.y - 6.0, at.y + 3.0);
        if beside.is_some() && c.travel(at, 8.0, 12.0) && c.shoot(id) {
            continue;
        }
        put += 1;
        if let Some(spot) = floor_below(c, at) {
            c.d.teleport(spot);
            c.d.wait(0.3);
            if c.shoot(id) {
                continue;
            }
        }
        if !c.d.kill(id, 30.0) {
            say(c, &format!("NOT KILLED: {}", who(c, id)));
        }
    }
    say(
        c,
        &format!("{what}: {shot} shot at, put somewhere {put} times"),
    );
}

fn who(c: &City, id: EntityId) -> String {
    let g = c.d.session().gameplay();
    g.puppet(id).map_or("gone".into(), |p| {
        let file = p.params_path.as_deref().unwrap_or("?");
        format!(
            "{} at {} health {} {:?}",
            file.rsplit('/').next().unwrap_or(file),
            p.position,
            p.health,
            p.ai.phase
        )
    })
}

/// The next level begins to load, or the pages after this one are up.
fn leaves(c: &mut City, seconds: f32) {
    let left = c.d.run_until(seconds, |d| !d.on_level());
    assert!(
        left,
        "the level goes on; last events {:#?}\n{}",
        c.d.recent(40),
        c.d.unsupported()
    );
    eprintln!("  THE LEVEL IS LEFT");
}

#[test]
#[ignore = "T09-710: data-gated, some minutes"]
fn the_end_of_1_6_is_played() {
    let _ = ss2_testkit::require_game_data!();
    let mut c = play("1_6_inside_temple", "Chapter007");
    let switch = awaited(&c, "Used", "StaticModel089")[0];
    let beside = switch + Vec3::new(1.5, 0.3, 0.0);
    // The way up to it is long and full of enemies; that it can be walked was found by `every_chapter_goes_on` (T07-099).
    go(&mut c, "the switch", beside, 1.0);
    c.d.wait(1.0);
    say(&c, &format!("at the switch {switch}"));
    c.d.playing_mut().session.look_at(switch);
    let key = c.d.use_key();
    c.press(key);
    c.d.expect("Destroyed@StaticModel090", 120.0);
    say(&c, "the stone is broken");
    fight(&mut c, "chapter 7", 15.0, 900.0);
    let door = area_near(&c, "Chapter008");
    go(&mut c, "the last hall", door, 1.0);
    c.d.expect("Started@Chapter008", 20.0);
    say(&c, "chapter 8");
    let item = awaited(&c, "AllPicked", "Item_Trigger")[0];
    go(&mut c, "the serious damage", item, 0.3);
    c.d.wait(4.0);
    fight(&mut c, "chapter 8", 15.0, 900.0);
    let out = area_near(&c, "Next Level Link");
    go(&mut c, "the way out", out, 1.0);
    leaves(&mut c, 60.0);
}

#[test]
#[ignore = "T09-710: data-gated, some minutes"]
fn the_end_of_3_3_is_played() {
    let _ = ss2_testkit::require_game_data!();
    let mut c = play("3_3_chaolin_chambers", "Chapter005");
    // The columns come up first; the symbol is the last thing they bring.
    c.d.wait(12.0);
    let symbol = c.d.place("Symbol_12");
    // The row of columns before the one with the symbol; the hindmost is the low one.
    let row = [60.0, 40.0, 20.0, 0.0].map(|z| symbol + Vec3::new(0.0, -8.5, z));
    assert!(
        over_the_pads(&mut c, &row, "Started@Chapter006"),
        "no way over the pads"
    );
    c.d.expect("Started@Chapter006", 20.0);
    c.d.wait(1.0);
    say(&c, "chapter 6");
    // The three fields at the room's far wall; the middle one brings the enemies whose death opens the way out.
    let mut fields = awaited(&c, "Activated", "DetectorArea001");
    fields.retain(|at| at.z < 0.0);
    assert_eq!(fields.len(), 3, "{fields:?}");
    for at in fields {
        go(&mut c, "a field", at, 0.5);
        c.d.wait(4.0);
        fight(&mut c, "behind a field", 6.0, 300.0);
    }
    let out = awaited(&c, "Activated", "DetectorArea004")[0];
    go(&mut c, "the way out", out, 0.5);
    leaves(&mut c, 60.0);
}
