//! T09-873, data-gated, does nothing unless asked: every boss fight from its first moment to its last,
//! without a window, played by a bot that shoots as a player can. For each of the seven end bosses
//! (`1_8`, `2_6`, `3_5`, `4_4`, `5_7`, `6_5`, `7_7`) it prints, as the fight goes, what a person would see and
//! hear: the scene, the music, the bar, the boss's state, its attacks, what hurts the player, the phases,
//! the helpers, the ammunition the arena gives, and how the fight ends and the level goes on.
//!
//! ```sh
//! SS2_BOSSES=kwongo SS2_BOSSES_STAGE=fight cargo test --release -p ss2-app --lib every_boss_fight -- --nocapture
//! ```
//!
//! | Variable | Meaning | Default |
//! |---|---|---|
//! | `SS2_BOSSES` | parts of the bosses' names (`kwongo`, `zumzum`, `chan`, `kleer`, `dragon`, `transformer`, `pyramid`), comma separated, or `all` | none: does nothing |
//! | `SS2_BOSSES_STAGE` | `fight` (full health, start to the next level), `death` (the player is killed at each change of the fight), `wound` (the boss is left with a sliver of health at each change and the fight goes on: killed during a phase change), `hit` (a huge single hit at each change), `leave` (the player is put out of the arena for 40 s at each change), `save` (quick save and load into a fresh app at each change, and the fight goes on from the load), `join` (a second player is seated at each change), or `list` | `fight` |
//! | `SS2_BOSSES_PLAYERS` | how many players the fight starts with (the others are guests carried in) | 1 |
//! | `SS2_BOSSES_DIFFICULTY` | `Tourist`, `Easy`, `Normal`, `Hard`, `Serious` | the profile's |
//! | `SS2_BOSSES_MAX` | the game-time cap of one fight, in seconds | 1500 |
//! | `SS2_BOSSES_LOADOUT` | `minigun` (the minigun, refilled when a place is taken), `arena` (what the arena gives, nothing is refilled) or `full` (every weapon, ammunition at the cap, once) | `minigun` |
//! | `SS2_BOSSES_CHAPTER` | the chapter to start the level at | the arena's first (the Pyramid: `Boss_Fight_Chapter`) |
//!
//! What the bot does that a player does not: it is put at a place with a clear line to the boss (a teleport) when
//! its shots do not land, and its health is kept at the most (what is hurt is counted, not lived through).
//! Everything else (the boss, its scripts, the hits, the hands, the shields) is the game.

use super::*;

#[path = "boss_pilot_tests.rs"]
pub(super) mod pilot;
use ss2_game::projectile::DamageTarget as _;
use ss2_game::weapon_data::{self, AmmoKind};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const BOSSES: [(&str, &str); 7] = [
    ("kwongo", "1_8_bossarena"),
    ("zumzum", "2_6_bossarena"),
    ("chan", "3_5_bossarena"),
    ("kleerofski", "4_4_bossarena"),
    ("dragon", "5_7_bossarena"),
    ("transformer", "6_5_bossarena"),
    ("pyramid", "7_7_mental"),
];

pub(super) fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn chosen() -> Vec<(&'static str, &'static str)> {
    let Some(asked) = env("SS2_BOSSES") else {
        return Vec::new();
    };
    let asked = asked.to_ascii_lowercase();
    BOSSES
        .iter()
        .copied()
        .filter(|(name, level)| {
            asked == "all"
                || asked
                    .split(',')
                    .any(|a| name.contains(a.trim()) || level.contains(a.trim()))
        })
        .collect()
}

/// The last part of a path, without its folders and its extension.
fn short(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// What one boss fight has shown so far: printed as it changes, summed up at the end.
#[derive(Default)]
pub(super) struct Watch {
    tag: String,
    state: Option<String>,
    anim: Option<String>,
    invulnerable: Option<bool>,
    pub(super) alive: Option<bool>,
    scene: Option<bool>,
    music: String,
    bar: Option<(String, i32)>,
    shown_events: usize,
    /// Events that are not printed (movements of markers, spawns), counted.
    quiet: BTreeMap<String, u32>,
    ride_key: Option<(i32, Option<i64>)>,
    said: BTreeMap<String, f32>,
    boss_id: Option<EntityId>,
    helpers: BTreeMap<String, usize>,
    /// Boss animation name: how often it began, and when first.
    attacks: BTreeMap<String, (u32, f32)>,
    /// Projectile class (hash): how many, first time, speed.
    shots: BTreeMap<u64, (u32, f32, f32)>,
    seen_shots: BTreeSet<String>,
    /// What hurt the player: the cause, how many times, the sum.
    hurts: BTreeMap<String, (u32, f32)>,
    /// The ammunition items that were in the arena at any time, by id: (kind, amount, first seen).
    items: BTreeMap<u64, (String, f32)>,
    /// Bullets the minigun fired (counted by drops of the count).
    /// Ammunition spent, by kind (counted by drops of the count).
    spent: BTreeMap<String, u32>,
    last_ammo: Option<Vec<u32>>,
    pub(super) phases: Vec<(f32, String)>,
    /// The moments the fight changes: a state, an invulnerability, a scene, a chapter.
    pub(super) marks: Vec<(f32, String)>,
    next_log: f32,
    /// `SS2_BOSSES_TRACK` (T09-877): the next second a place line is due, and the last place seen.
    track_next: f32,
    track_last: Option<Vec3>,
    pub(super) lowest: f32,
    pub(super) lines: Vec<String>,
}

impl Watch {
    pub(super) fn new(tag: &str) -> Self {
        Self {
            tag: tag.to_string(),
            lowest: f32::MAX,
            ..Self::default()
        }
    }

    pub(super) fn say(&mut self, d: &Driver, what: &str) {
        let is_mark = what.starts_with("STATE ")
            || what.starts_with("INVULNERABLE")
            || what.starts_with("VULNERABLE")
            || what.starts_with("SCENE begins")
            || (what.starts_with("EVENT")
                && what.contains("Started@")
                && !what.contains("Next Level"));
        if is_mark {
            self.marks.push((d.time(), what.chars().take(60).collect()));
        }
        let line = format!("[{}] t={:7.1} {what}", self.tag, d.time());
        eprintln!("{line}");
        self.lines.push(line);
    }
}

/// The boss's animation, behaviour state and the rest, for a line.
pub(super) fn boss_view(d: &Driver) -> Option<BossView> {
    thread_local! {
        /// The parameter file of the boss last registered: after the world went back to a chapter, the boss is
        /// another entity that nobody registered, and the fight is still the same.
        static BOSS_PATH: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }
    let g = d.session().gameplay();
    if let Some((id, _)) = g.boss() {
        let path = g.puppet(id).and_then(|p| p.params_path.clone());
        BOSS_PATH.with(|b| *b.borrow_mut() = path);
        return view_of(d, id);
    }
    let path = BOSS_PATH.with(|b| b.borrow().clone())?;
    let id = g
        .alive_puppets()
        .filter(|p| {
            p.alive && p.max_health >= 1000.0 && p.params_path.as_deref() == Some(path.as_str())
        })
        .map(|p| p.entity)
        .next()?;
    view_of(d, id)
}

pub(super) type BossView = (EntityId, Vec3, f32, f32, bool, bool, String, Option<String>);

/// The puppet `id` as [`boss_view`] shows the boss (also after the boss is no longer registered).
fn view_of(d: &Driver, id: EntityId) -> Option<BossView> {
    let g = d.session().gameplay();
    let p = g.puppet(id)?;
    let state = p
        .brain
        .as_ref()
        .and_then(|b| b.def.states.get(usize::from(p.blackboard.state)))
        .map_or_else(|| format!("#{}", p.blackboard.state), |s| s.name.clone());
    Some((
        id,
        p.position,
        p.health,
        p.max_health,
        p.alive,
        p.invulnerable,
        state,
        p.actions.animation().map(str::to_string),
    ))
}

/// The effect of an item as `kind amount`, read from its debug form (the field is private).
fn item_effect(item: &ss2_game::entities::ItemRuntime) -> String {
    let text = format!("{item:?}");
    let Some(from) = text.find("effect: ") else {
        return "?".into();
    };
    let rest = &text[from + 8..];
    let mut depth = 0i32;
    let mut end = rest.len();
    for (i, c) in rest.char_indices() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                end = i;
                break;
            }
            _ => {}
        }
        if depth < 0 {
            end = i;
            break;
        }
    }
    rest[..end].split_whitespace().collect::<Vec<_>>().join(" ")
}

fn effect_of_ammo(effect: &str) -> Option<(String, f32)> {
    // `Ammo { kind: Bullets, amount: 300 }`
    let kind = effect
        .split("kind: ")
        .nth(1)?
        .split([',', ' ', '}'])
        .next()?
        .to_string();
    let amount = effect
        .split("amount: ")
        .nth(1)?
        .split([',', ' ', '}'])
        .next()?
        .parse()
        .ok()?;
    Some((kind, amount))
}

impl Watch {
    /// Look at the game after a frame, print what changed.
    pub(super) fn observe(&mut self, d: &mut Driver, before: (f32, f32)) {
        let now = d.time();
        // What the player lost this frame (the vitals were put back before it).
        let lost = (before.0 - d.session().health()) + (before.1 - d.session().armor());
        let boss = boss_view(d);
        if let Some(b) = &boss {
            if self.boss_id.is_some_and(|id| id != b.0) {
                let registered = d.session().gameplay().boss().is_some();
                self.say(d, &format!("THE BOSS IS ANOTHER ENTITY NOW (the world went back to a chapter); registered {registered}"));
            }
            self.boss_id = Some(b.0);
        }
        if boss.is_none() && self.alive == Some(true) {
            self.say(d, "DIED (the boss is gone)");
            self.alive = Some(false);
        }
        if lost > 0.5 {
            let cause = self.cause(d, boss.as_ref());
            let e = self.hurts.entry(cause.clone()).or_insert((0, 0.0));
            e.0 += 1;
            e.1 += lost;
            if e.0 <= 3 {
                self.say(d, &format!("HURT {lost:.0} by {cause}"));
            }
        }
        // Events the scripts were given.
        let from = self.shown_events;
        self.shown_events = d.events.len();
        let mut batch: BTreeMap<String, u32> = BTreeMap::new();
        for (t, e) in &d.events[from..] {
            const NOISE: [&str; 12] = [
                "Idle@",
                "Damaged@",
                "ReportDamage",
                "TacticMarkerReached@",
                "Destroyed@",
                "OneSpawned@",
                "SpawneeAvailable@",
                "GroupSpawned@",
                "OneKilled@",
                "GroupKilled@",
                "Spawner start",
                "Booted@",
            ];
            if NOISE.iter().any(|n| e.starts_with(n)) {
                *self
                    .quiet
                    .entry(e.split('@').next().unwrap_or("").to_string())
                    .or_insert(0) += 1;
                continue;
            }
            // A script that sends the same event every second says it once in twenty.
            let last = self.said.get(e).copied().unwrap_or(f32::MIN);
            if *t - last < 20.0
                && last > f32::MIN
                && !e.contains("Died")
                && !e.starts_with("PlayerBorn")
            {
                *self
                    .quiet
                    .entry(e.split('@').next().unwrap_or("").to_string())
                    .or_insert(0) += 1;
                continue;
            }
            self.said.insert(e.clone(), *t);
            *batch.entry(e.clone()).or_insert(0) += 1;
        }
        if !batch.is_empty() {
            let text: Vec<String> = batch
                .into_iter()
                .map(|(e, n)| if n > 1 { format!("{e} x{n}") } else { e })
                .collect();
            self.say(d, &format!("EVENT {}", text.join(", ")));
        }
        if let Some((_, at, health, max, alive, invulnerable, state, anim)) = boss.clone() {
            self.lowest = self.lowest.min(health);
            if self.state.as_deref() != Some(state.as_str()) {
                self.say(
                    d,
                    &format!(
                        "STATE {} -> {state} (health {health:.0}/{max:.0} at {at:.0?})",
                        self.state.as_deref().unwrap_or("-")
                    ),
                );
                self.phases.push((now, format!("state {state}")));
                self.state = Some(state);
            }
            if self.invulnerable != Some(invulnerable) {
                self.say(
                    d,
                    &format!(
                        "{} (health {health:.0}/{max:.0})",
                        if invulnerable {
                            "INVULNERABLE"
                        } else {
                            "VULNERABLE"
                        }
                    ),
                );
                self.invulnerable = Some(invulnerable);
            }
            if self.alive != Some(alive) {
                self.say(
                    d,
                    &format!(
                        "{} (health {health:.0})",
                        if alive { "ALIVE" } else { "DIED" }
                    ),
                );
                self.alive = Some(alive);
            }
            if self.anim != anim {
                if let Some(a) = &anim {
                    let e = self.attacks.entry(a.clone()).or_insert((0, now));
                    e.0 += 1;
                }
                self.anim = anim;
            }
        }
        // The bar.
        let bar = d.session().gameplay().boss_bar();
        let key = bar
            .as_ref()
            .map(|(n, f)| (n.clone(), (f * 100.0).round() as i32));
        if key.as_ref().map(|k| &k.0) != self.bar.as_ref().map(|k| &k.0) {
            self.say(
                d,
                &format!(
                    "BAR {} (the script's name {:?}, the character's {:?})",
                    key.as_ref()
                        .map_or("gone".to_string(), |k| format!("shown at {}%", k.1)),
                    bar.as_ref().map(|b| b.0.clone()),
                    self.bar_name(d)
                ),
            );
        }
        self.bar = key;
        // The scene.
        let scene = d.session().gameplay().current_camera().is_some();
        if self.scene != Some(scene) {
            if scene || self.scene.is_some() {
                self.say(d, if scene { "SCENE begins" } else { "SCENE ends" });
            }
            self.scene = Some(scene);
        }
        // The music.
        let view = d.session().gameplay().music_view();
        let music = match view.current {
            None => "none".to_string(),
            Some(cur) => {
                let slot = &view.slots[cur.index()];
                format!("{cur:?} {}", slot.sound.as_deref().map_or("-", short))
            }
        };
        if music != self.music {
            self.say(d, &format!("MUSIC {music}"));
            self.music = music;
        }
        // Projectiles in flight.
        let boss_at = boss.as_ref().map(|b| b.1);
        let mut fresh = Vec::new();
        for p in d.session().projectiles().views() {
            let key = format!("{:?}", p.id);
            if self.seen_shots.insert(key) {
                fresh.push((p.source.0, p.velocity.length(), p.position));
            }
        }
        for (source, speed, at) in fresh {
            let near = boss_at.is_none_or(|b| b.distance(at) < 400.0);
            if near {
                let e = self.shots.entry(source).or_insert((0, now, speed));
                e.0 += 1;
            }
        }
        // The helpers: the others that fight.
        if (now * 10.0) as i64 % 20 == 0 {
            let mut helpers: BTreeMap<String, usize> = BTreeMap::new();
            let g = d.session().gameplay();
            let boss_id = g.boss().map(|b| b.0);
            for p in g.alive_puppets() {
                if Some(p.entity) != boss_id && p.present() {
                    let who = p.params_path.as_deref().map_or("?", short).to_string();
                    let side = if p.alignment == ss2_game::entities::Alignment::Evil {
                        "foe"
                    } else {
                        "friend"
                    };
                    *helpers.entry(format!("{side} {who}")).or_insert(0) += 1;
                }
            }
            if helpers != self.helpers {
                let text: Vec<String> = helpers.iter().map(|(k, n)| format!("{k} x{n}")).collect();
                self.say(
                    d,
                    &format!(
                        "HELPERS {}",
                        if text.is_empty() {
                            "none".into()
                        } else {
                            text.join(", ")
                        }
                    ),
                );
                self.helpers = helpers;
            }
        }
        // Ammunition lying about.
        if (now * 10.0) as i64 % 10 == 0 {
            self.census(d);
        }
        // The ride the player sits in: its health and ammunition.
        if let Some(ride) = d.session().riding() {
            let g = d.session().gameplay();
            if let Some(p) = g.puppet(ride) {
                let key = (p.health.max(0.0) / p.max_health.max(1.0) * 20.0).round() as i32 * 5;
                let ammo = g.ride_ammo(ride, 0);
                if self.ride_key != Some((key, ammo)) {
                    let name = p.params_path.as_deref().map_or("?", short).to_string();
                    let (health, max) = (p.health, p.max_health);
                    self.say(
                        d,
                        &format!("RIDE {name} health {health:.0}/{max:.0} ammunition {ammo:?}"),
                    );
                    self.ride_key = Some((key, ammo));
                }
            }
        } else if self.ride_key.take().is_some() {
            self.say(d, "RIDE left or lost");
        }
        // Ammunition spent.
        if let Some(counts) = d.playing().and_then(|p| p.weapons.as_ref()).map(|w| {
            AmmoKind::ALL
                .iter()
                .map(|k| w.ammo().count(*k))
                .collect::<Vec<u32>>()
        }) {
            if let Some(last) = &self.last_ammo {
                for (i, kind) in AmmoKind::ALL.iter().enumerate() {
                    if counts[i] < last[i] {
                        *self.spent.entry(format!("{kind:?}")).or_insert(0) += last[i] - counts[i];
                    }
                }
            }
            self.last_ammo = Some(counts);
        }
        // `SS2_BOSSES_TRACK`: where the boss is and how fast he goes, every second.
        if now >= self.track_next && env("SS2_BOSSES_TRACK").is_some() {
            self.track_next = now + 1.0;
            if let Some((_, at, _, _, alive, _, state, anim)) = boss.clone() {
                let speed = self.track_last.map_or(0.0, |last| at.distance(last));
                self.track_last = Some(at);
                let feet = d.session().feet();
                self.say(
                    d,
                    &format!(
                        "BOSSPOS {at:.0?} speed {speed:.0} {state} {} dist {:.0} {}",
                        anim.as_deref().unwrap_or("-"),
                        at.distance(feet),
                        if alive { "" } else { "dead" }
                    ),
                );
            }
        }
        // A line every ten seconds.
        if now >= self.next_log {
            self.next_log = now + 10.0;
            if let Some((_, at, health, max, alive, invulnerable, state, anim)) = boss {
                let feet = d.session().feet();
                self.say(
                    d,
                    &format!(
                        "boss {health:.0}/{max:.0} {} {} {state} {} dist {:.0}; player {:.0}+{:.0}, bullets {} weapon {:?}",
                        if alive { "alive" } else { "dead" },
                        if invulnerable { "invulnerable" } else { "open" },
                        anim.as_deref().unwrap_or("-"),
                        at.distance(feet),
                        d.session().health(),
                        d.session().armor(),
                        self.last_ammo.as_ref().map_or(0, |a| a[0]),
                        d.playing().and_then(|p| p.weapons.as_ref()).and_then(|w| w.current())
                    ),
                );
            } else {
                self.say(d, "no boss registered");
            }
        }
    }

    fn bar_name(&self, d: &Driver) -> Option<String> {
        let g = d.session().gameplay();
        let path = g.boss_params_path()?;
        let vfs = d.a.levels.vfs()?;
        ss2_game::rides::boss_name(vfs, path)
    }

    /// What most likely hurt the player this frame.
    fn cause(&self, d: &Driver, boss: Option<&BossView>) -> String {
        let feet = d.session().feet();
        let mut near_shot = None;
        for p in d.session().projectiles().views() {
            let dist = p.position.distance(feet);
            if dist < 25.0 && near_shot.is_none_or(|(_, best)| dist < best) {
                near_shot = Some((p.source.0, dist));
            }
        }
        if let Some((source, _)) = near_shot {
            return format!("projectile {source:016x}");
        }
        if let Some((_, at, _, _, _, _, _, anim)) = boss {
            return format!(
                "boss body or blast ({}) at {:.0} m",
                anim.as_deref().unwrap_or("-"),
                at.distance(feet)
            );
        }
        "something else".into()
    }

    /// Items the arena has, counted once each, and told when they appear.
    fn census(&mut self, d: &mut Driver) {
        let mut found = Vec::new();
        for item in d.session().gameplay().alive_items() {
            let id = item.entity.to_u64();
            if self.items.contains_key(&id) {
                continue;
            }
            let effect = item_effect(item);
            let what = match effect_of_ammo(&effect) {
                Some((kind, amount)) if effect.contains("Ammo") => format!("{kind} {amount}"),
                _ => effect,
            };
            found.push((id, what, item.position));
        }
        for (id, what, at) in found {
            self.say(d, &format!("ITEM appears: {what} at {at:.0?}"));
            self.items.insert(id, (what, d.time()));
        }
    }

    /// The end of a fight, in a few lines.
    pub(super) fn sum_up(&self, d: &Driver) {
        eprintln!("---- [{}] summary at t={:.1}", self.tag, d.time());
        eprintln!(
            "attacks (boss animations): {}",
            self.attacks
                .iter()
                .map(|(k, (n, t))| format!("{k} x{n} (first {t:.0} s)"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        eprintln!(
            "projectiles from the boss: {}",
            self.shots
                .iter()
                .map(|(k, (n, t, v))| format!("{k:016x} x{n} (first {t:.0} s, {v:.0} m/s)"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        eprintln!(
            "what hurt the player: {}",
            self.hurts
                .iter()
                .map(|(k, (n, sum))| format!("{k}: {n} times, {sum:.0}"))
                .collect::<Vec<_>>()
                .join("; ")
        );
        let mut by_kind: BTreeMap<String, (u32, f32)> = BTreeMap::new();
        for (what, _) in self.items.values() {
            let e = by_kind.entry(what.clone()).or_insert((0, 0.0));
            e.0 += 1;
        }
        eprintln!(
            "items seen in the arena (effect: how many): {}",
            by_kind
                .iter()
                .map(|(k, (n, _))| format!("{k}: {n}"))
                .collect::<Vec<_>>()
                .join("; ")
        );
        eprintln!(
            "ammunition spent (drops of the count, refills not counted): {:?}",
            self.spent
        );
        eprintln!(
            "events not printed: {}",
            self.quiet
                .iter()
                .map(|(k, n)| format!("{k} x{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

/// Every weapon, and as much ammunition as can be carried: a player who comes to the arena late in the campaign.
fn give_everything(d: &mut Driver) {
    let Some(weapons) = d.playing_mut().weapons.as_mut() else {
        return;
    };
    for index in ss2_game::weapon_data::player_weapon_indices() {
        weapons.receive_weapon(index);
    }
    for kind in AmmoKind::ALL {
        let cap = weapon_data::ammo_cap(kind);
        weapons.ammo_mut().set_cap(kind, cap);
        weapons.ammo_mut().add(kind, cap);
    }
}

/// The strongest weapon a player would pick against a big boss, that has ammunition for a shot.
fn pick_weapon(d: &mut Driver) {
    const ORDER: [u16; 9] = [5, 8, 4, 3, 2, 6, 10, 7, 12];
    let Some(weapons) = d.playing().and_then(|p| p.weapons.as_ref()) else {
        return;
    };
    let usable = |i: u16| {
        weapons.owned().contains(i)
            && weapon_data::weapon_ammo(i)
                .is_none_or(|(kind, cost)| weapons.ammo().count(kind) >= cost)
    };
    let want = ORDER.iter().copied().find(|&i| usable(i));
    let (current, switching) = (weapons.current(), weapons.is_switching());
    if let Some(i) = want
        && current != Some(i)
        && !switching
    {
        d.a.request_weapon_switch(SwitchRequest::Index(i));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Role {
    /// Shoots the boss from places with a clear line.
    Generic,
    /// Opens the diamond hands, then shoots the boss.
    Kleerofski,
    /// Picks the arrows, sits in the crossbow turret and shoots them.
    Dragon,
    /// Keeps out of the way, boards the helicopter and rockets the boss.
    Transformer,
    /// Flies the fighter, shoots at the crystal and keeps ahead of the walk.
    Pyramid,
    /// Kwongo's arena (`SS2_BOSSES_GUNS`): sits in the machine guns of the arena, one after the other.
    Guns,
    /// The Transformer's arena (`SS2_BOSSES_PILOT`, T09-877): a pilot that uses the app's input only.
    Pilot,
}

impl Role {
    fn of(level: &str) -> Self {
        match level {
            "4_4_bossarena" => Self::Kleerofski,
            "5_7_bossarena" => Self::Dragon,
            "6_5_bossarena" if env("SS2_BOSSES_PILOT").is_some() => Self::Pilot,
            // `SS2_BOSSES_ONFOOT` (T09-877): the Transformer fought from the ground with what the player carries.
            "6_5_bossarena" if env("SS2_BOSSES_ONFOOT").is_some() => Self::Generic,
            "6_5_bossarena" => Self::Transformer,
            "7_7_mental" => Self::Pyramid,
            "1_8_bossarena" if env("SS2_BOSSES_GUNS").is_some() => Self::Guns,
            _ => Self::Generic,
        }
    }
}

/// The player: a bot that shoots at the boss as a person does, from a place with a clear line.
pub(super) struct Bot {
    place_until: f32,
    attempt: u32,
    best: f32,
    best_at: f32,
    /// Whether the minigun is refilled when a place is taken.
    pub(super) refill: bool,
    /// Whether the bot picks the weapon itself (the loadout is not the minigun's).
    pub(super) picks: bool,
    next_pick: f32,
    pub(super) role: Role,
    /// The floor of the arena (Kleerofski's hands are shot from it).
    ground: f32,
    /// The hand being shot, and when its place was chosen.
    hand: Option<(EntityId, u32)>,
    /// Dragon: whether the player has just left the turret.
    since_use: f32,
    /// Pyramid: whether the player is flying back.
    back: bool,
    /// Pyramid: how often the fighter was mended (a stand-in for a player who looks after it).
    pub(super) mended: u32,
    /// The pilot of T09-877.
    pilot: Option<pilot::Pilot>,
    /// T08-118: since when the player has been dead, and whether he was dead in the last step. The press that brings a
    /// dead player back is spent on the respawn: the new player's weapon waits for the next press (as it does for a
    /// person, who lets go of the key), so a bot that holds the key down never fires again.
    dead_since: Option<f32>,
    was_dead: bool,
    /// T08-122: the fire key stays up until this time after a respawn (the new body's weapon takes a moment to be ready).
    quiet_until: f32,
    /// T08-118: whether a new place is taken every few seconds, whatever the boss's health does. The single player's bot
    /// stays where it stands while the boss loses health; beside a second shooter it then stands where it hits
    /// nothing for as long as the other one does the work.
    pub(super) keep_moving: bool,
}

impl Bot {
    pub(super) fn new(level: &str) -> Self {
        Self {
            place_until: 0.0,
            attempt: 0,
            best: f32::MAX,
            best_at: 0.0,
            // The Pyramid is fought from a fighter, which has guns of its own.
            refill: level != "7_7_mental"
                && env("SS2_BOSSES_PILOT").is_none()
                && env("SS2_BOSSES_LOADOUT").is_none_or(|l| l == "minigun"),
            picks: level != "7_7_mental"
                && env("SS2_BOSSES_PILOT").is_none()
                && env("SS2_BOSSES_LOADOUT").is_some_and(|l| l != "minigun"),
            next_pick: 0.0,
            role: Role::of(level),
            ground: 0.0,
            hand: None,
            since_use: 0.0,
            back: false,
            mended: 0,
            dead_since: None,
            was_dead: false,
            quiet_until: 0.0,
            keep_moving: false,
            pilot: (level == "6_5_bossarena")
                .then(|| env("SS2_BOSSES_PILOT"))
                .flatten()
                .and_then(|n| pilot::Style::named(&n))
                .map(pilot::Pilot::new),
        }
    }

    /// One frame of play: aim and fire, then the frame and what the watch sees of it.
    pub(super) fn step(&mut self, d: &mut Driver, w: &mut Watch) -> bool {
        // T08-118: dead, he waits out the view of his body and presses fire once; alive again, he lets go for a frame.
        let alive = d.session().health() > 0.0;
        if !alive || self.was_dead || d.time() < self.quiet_until {
            let now = d.time();
            if alive {
                if self.was_dead {
                    self.quiet_until = now
                        + env("SS2_BOSSES_QUIET")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0.0);
                }
                self.was_dead = false;
                self.dead_since = None;
                d.set_firing(false);
            } else {
                let since = *self.dead_since.get_or_insert(now);
                self.was_dead = true;
                // T08-122: a person taps the key (the press that respawns must be one: `step_death` wants the key up before);
                // `SS2_BOSSES_TAP` makes the bot do it, a key held down from before the view is over never respawns.
                // T08-121: `SS2_HOST_WAIT` is how long the host looks at the screen (the game wants 1 s at least).
                let held = now - since
                    > env("SS2_HOST_WAIT")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1.5);
                d.set_firing(if env("SS2_BOSSES_TAP").is_some() {
                    held && ((now - since) * 2.0) as i64 % 2 == 0
                } else {
                    held
                });
            }
            let before = d.refill;
            let ok = d.frame();
            if d.playing().is_some() {
                w.observe(d, before);
            }
            return ok;
        }
        // T08-122: the hands are busy (the game spent the held fire key on a respawn or a restored chapter: the weapon waits
        // for the next press, as it does for a person): the key goes up for a frame, as a person's would when the gun stays
        // silent. Found in ZumZum's fight, where the host's gun was silent for 370 s after the arena script's respawn.
        if d.firing && d.session().hands_busy() && d.session().gameplay().carried_prop().is_none() {
            d.set_firing(false);
            let before = d.refill;
            let ok = d.frame();
            if d.playing().is_some() {
                w.observe(d, before);
            }
            return ok;
        }
        // T09-877 (`SS2_BOSSES_VALVE`): the item the Transformer's script lays out 480 s on, picked up where it lies
        // (a stand-in for the walk to it).
        if self.role == Role::Generic && env("SS2_BOSSES_VALVE").is_some() {
            let key = d
                .session()
                .gameplay()
                .alive_items()
                .map(|item| item.position)
                .find(|at| at.distance(Vec3::new(-244.0, 8.0, -1222.0)) < 6.0);
            if let Some(at) = key {
                d.teleport(at);
                self.place_until = d.time() + 6.0;
            }
        }
        match self.role {
            Role::Kleerofski if self.hands_to_open(d) => self.step_hands(d),
            Role::Dragon => self.step_dragon(d),
            Role::Transformer => self.step_transformer(d),
            Role::Pyramid => self.step_pyramid(d),
            Role::Guns => self.step_guns(d),
            Role::Pilot => {
                if let Some(mut pilot) = self.pilot.take() {
                    pilot.step(d, w);
                    self.pilot = Some(pilot);
                }
            }
            _ => self.step_generic(d),
        }
        // A pilot is not topped up: what it loses is the difference to what it had.
        let before = if self.pilot.is_some() && d.playing().is_some() {
            (d.session().health(), d.session().armor())
        } else {
            d.refill
        };
        let ok = d.frame();
        if d.playing().is_some() {
            w.observe(d, before);
        }
        ok
    }

    fn step_generic(&mut self, d: &mut Driver) {
        let now = d.time();
        let Some((_, at, health, _, alive, invulnerable, ..)) = boss_view(d) else {
            d.set_firing(false);
            return;
        };
        if health < self.best - 1.0 {
            self.best = health;
            self.best_at = now;
        }
        let aim = d
            .session()
            .gameplay()
            .boss()
            .and_then(|(id, _)| d.session().gameplay().puppet(id).map(|p| p.aim_point()))
            .unwrap_or(at);
        if alive && !invulnerable && d.session().gameplay().current_camera().is_none() {
            if now >= self.place_until {
                if now - self.best_at > 3.0 || self.place_until == 0.0 || self.keep_moving {
                    let spot = |n: u32| {
                        let angle = n as f32 * 2.4;
                        let distance = [45.0, 25.0, 70.0, 12.0][(n / 3 % 4) as usize];
                        let up = [0.5, 3.0, 0.5, 8.0][(n / 5 % 4) as usize];
                        at + Vec3::new(angle.cos() * distance, up, angle.sin() * distance)
                    };
                    let next = (self.attempt..self.attempt + 24)
                        .find(|&n| d.can_shoot_from(spot(n), aim))
                        .unwrap_or(self.attempt);
                    d.teleport(spot(next));
                    self.attempt = next + 1;
                }
                self.place_until = now + 4.0;
                if self.refill {
                    d.arm();
                }
            }
            if self.picks && now >= self.next_pick {
                self.next_pick = now + 0.5;
                pick_weapon(d);
            }
            d.playing_mut().session.look_at(aim);
            d.set_firing(true);
        } else {
            d.set_firing(false);
        }
    }

    /// Kwongo's machine guns: the nearest one still standing is boarded and fired until it is spent, shot to
    /// pieces or the boss is dead; then the next.
    fn step_guns(&mut self, d: &mut Driver) {
        let now = d.time();
        let Some((_, at, _, _, alive, ..)) = boss_view(d) else {
            d.set_firing(false);
            return;
        };
        if !alive {
            d.set_firing(false);
            return;
        }
        let feet = d.session().feet();
        let (aim, gun) = {
            let g = d.session().gameplay();
            let aim = g
                .boss()
                .and_then(|(id, _)| g.puppet(id))
                .map_or(at, |p| p.aim_point());
            let gun = g
                .alive_puppets()
                .filter(|p| {
                    p.alive
                        && p.params_path
                            .as_deref()
                            .is_some_and(|s| s.ends_with("Kwongo_MachineGun.ep"))
                })
                .min_by(|a, b| {
                    a.position
                        .distance(feet)
                        .total_cmp(&b.position.distance(feet))
                })
                .map(|p| (p.entity, p.position));
            (aim, gun)
        };
        if let Some(ride) = d.session().riding() {
            let left = d.session().gameplay().ride_ammo(ride, 0);
            d.playing_mut().session.look_at(aim);
            if left == Some(0) && now - self.since_use > 3.0 {
                d.set_firing(false);
                let key = d.use_key();
                d.key(key, true);
                d.frame();
                d.key(key, false);
                self.since_use = now;
                return;
            }
            d.set_firing(true);
            return;
        }
        d.set_firing(false);
        if now - self.since_use < 1.0 {
            return;
        }
        if let Some((gun, gun_at)) = gun {
            d.teleport(gun_at + Vec3::new(0.0, 0.5, -2.5));
            d.playing_mut().session.enter_ride(gun, 0);
            self.since_use = now;
        } else {
            // The guns are gone (his hands crush them when he comes up close): the player's own weapons.
            if self.picks {
                pick_weapon(d);
            }
            self.step_generic(d);
        }
    }

    /// Kleerofski: while the circle is not closed, the hands that are shut are shot open.
    fn hands_to_open(&self, d: &Driver) -> bool {
        !d.seen("CircleClosed@LastDiamond")
            && d.session()
                .gameplay()
                .diamond_hands()
                .any(|h| h.health() > 0)
    }

    fn step_hands(&mut self, d: &mut Driver) {
        let feet = d.session().feet();
        if self.ground == 0.0 {
            self.ground = feet.y + 0.5;
        }
        let hand = d
            .session()
            .gameplay()
            .diamond_hands()
            .filter(|h| h.health() > 0)
            .min_by(|a, b| a.centre.distance(feet).total_cmp(&b.centre.distance(feet)))
            .map(|h| (h.entity, h.centre));
        let Some((id, at)) = hand else {
            d.set_firing(false);
            return;
        };
        let mut tries = self.hand.filter(|h| h.0 == id).map_or(0, |h| h.1);
        if self.hand.is_none_or(|h| h.0 != id) || !d.can_shoot_from(feet, at) {
            let ground = self.ground;
            let spot = |n: u32| {
                let angle = n as f32 * 0.9;
                let distance = 20.0 + (n % 5) as f32 * 8.0;
                Vec3::new(
                    at.x + angle.cos() * distance,
                    ground,
                    at.z + angle.sin() * distance,
                )
            };
            if let Some(n) = (tries..tries + 120).find(|&n| d.can_shoot_from(spot(n), at)) {
                d.teleport(spot(n));
                tries = n + 1;
            }
        }
        self.hand = Some((id, tries));
        if self.refill && d.time() >= self.place_until {
            self.place_until = d.time() + 4.0;
            d.arm();
        }
        d.playing_mut().session.look_at(at);
        d.set_firing(true);
    }

    /// The Dragon: pick the arrows up, sit in the crossbow turret, shoot them at it when it passes, get out when they
    /// are spent and pick them up again as they come back.
    fn step_dragon(&mut self, d: &mut Driver) {
        let me = ss2_game::entities::player_entity_id(0);
        let now = d.time();
        let g = d.session().gameplay();
        let turret = g
            .alive_puppets()
            .find(|p| {
                p.params_path
                    .as_deref()
                    .is_some_and(|s| s.ends_with("Turret_CrossBow.ep"))
            })
            .map(|p| (p.entity, p.position));
        let boss = boss_view(d).map(|b| (b.1, b.4));
        let aim = g
            .boss()
            .and_then(|(id, _)| g.puppet(id))
            .map(|p| p.aim_point());
        let arrows: Vec<Vec3> = g
            .alive_items()
            .filter(|i| {
                i.model_path
                    .as_deref()
                    .is_some_and(|m| m.ends_with("CrossBow_Item.mdl"))
            })
            .map(|i| i.position)
            .collect();
        let held = g.custom_data(me);
        let (Some((turret, turret_at)), Some((_, alive))) = (turret, boss) else {
            d.set_firing(false);
            return;
        };
        if !alive {
            d.set_firing(false);
            return;
        }
        if let Some(ride) = d.session().riding() {
            let left = d.session().gameplay().ride_ammo(ride, 0).unwrap_or(0);
            if left == 0 && now - self.since_use > 3.0 {
                // Spent: out of the turret with the use key, and on to the arrows.
                d.set_firing(false);
                let key = d.use_key();
                d.key(key, true);
                d.frame();
                d.key(key, false);
                self.since_use = now;
                return;
            }
            if let Some(aim) = aim {
                d.playing_mut().session.look_at(aim);
            }
            let near = boss.is_some_and(|b| b.0.distance(d.session().feet()) < 120.0);
            d.set_firing(near && left > 0);
            return;
        }
        d.set_firing(false);
        if now - self.since_use < 1.0 {
            return;
        }
        if held < 8 && !arrows.is_empty() {
            // The nearest arrow lying about.
            let feet = d.session().feet();
            if let Some(a) = arrows
                .iter()
                .min_by(|a, b| a.distance(feet).total_cmp(&b.distance(feet)))
            {
                d.teleport(*a);
            }
        } else if held > 0 {
            d.teleport(turret_at + Vec3::new(2.0, 0.0, 0.0));
            d.playing_mut().session.enter_ride(turret, 0);
            self.since_use = now;
        }
    }

    /// The Transformer: out of his way on foot (a place with a clear line some 130 m from him), then the helicopter.
    fn step_transformer(&mut self, d: &mut Driver) {
        let now = d.time();
        let Some((id, at, _, _, alive, invulnerable, state, _)) = boss_view(d) else {
            d.set_firing(false);
            return;
        };
        if !alive {
            d.set_firing(false);
            return;
        }
        let heli = d
            .session()
            .gameplay()
            .alive_puppets()
            .filter(|p| {
                p.params_path
                    .as_deref()
                    .is_some_and(|p| p.contains("PlayerHelicopter"))
            })
            .map(|p| p.entity)
            .max_by_key(|e| e.to_u64());
        if d.session().riding().is_none() {
            if let Some(heli) = heli {
                if d.playing_mut().session.enter_ride(heli, 0) {
                    self.place_until = now;
                }
                return;
            }
            // On foot, until there is a helicopter: out of the walk's way.
            if at.distance(d.session().feet()) < 90.0 && now >= self.place_until {
                let aim = at + Vec3::Y * 10.0;
                let spot = |n: u32| {
                    let angle = n as f32 * 0.7;
                    at + Vec3::new(angle.cos() * 130.0, 1.0, angle.sin() * 130.0)
                };
                if let Some(n) =
                    (self.attempt..self.attempt + 40).find(|&n| d.can_shoot_from(spot(n), aim))
                {
                    d.teleport(spot(n));
                    self.attempt = n + 1;
                }
                self.place_until = now + 2.0;
            }
            // Where he can be hurt (Static, on foot, with no helicopter yet), the minigun does it.
            d.set_firing(false);
            return;
        }
        let _ = (id, invulnerable, state);
        // A player flies out of the way of what is shot at him; the tool cannot, so the helicopter is mended below
        // half (counted, and said in the summary).
        if let Some(ride) = d.session().riding()
            && let Some(r) = d.playing_mut().session.gameplay_mut().puppet_mut(ride)
            && r.health < r.max_health * 0.5
        {
            r.health = r.max_health;
            self.mended += 1;
        }
        let aim = d
            .session()
            .gameplay()
            .puppet(id)
            .map(|p| p.aim_point())
            .unwrap_or(at);
        d.playing_mut().session.look_at(aim);
        // One press a shot: the fire key starts the rockets' series (`SS2_BOSSES_MUTE`, T08-122: this one does not shoot).
        d.set_firing(!d.firing && env("SS2_BOSSES_MUTE").is_none());
    }

    /// The Pyramid: the fighter shoots at the crystal and flies backwards as the Pyramid walks up to it.
    fn step_pyramid(&mut self, d: &mut Driver) {
        let Some(id) = d
            .session()
            .gameplay()
            .named_entities()
            .find(|(_, n)| *n == "Pyramid")
            .map(|(id, _)| id)
        else {
            d.set_firing(false);
            return;
        };
        let Some(p) = d.session().gameplay().puppet(id).filter(|p| p.alive) else {
            d.set_firing(false);
            return;
        };
        let crystal = p
            .world_from_model()
            .transform_point3(Vec3::new(0.0, 40.0, -28.0));
        let z = p.position.z;
        let gap = d.session().feet().z - (z + 205.0);
        if self.back != (gap < if self.back { 150.0 } else { 60.0 }) {
            self.back = !self.back;
            d.key(KeyCode::S, self.back);
        }
        if let Some(ride) = d.session().riding()
            && let Some(r) = d.playing_mut().session.gameplay_mut().puppet_mut(ride)
            && r.health < r.max_health * 0.5
        {
            r.health = r.max_health;
            self.mended += 1;
        }
        d.playing_mut().session.look_at(crystal);
        d.set_firing(true);
    }
}

/// The app on the level, with the players and the difficulty `SS2_BOSSES_PLAYERS` and `SS2_BOSSES_DIFFICULTY` ask for.
pub(super) fn start_driver(level: &str) -> Option<Driver> {
    let chapter = env("SS2_BOSSES_CHAPTER")
        .or_else(|| (level == "7_7_mental").then(|| "Boss_Fight_Chapter".to_string()));
    let players: usize = env("SS2_BOSSES_PLAYERS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let difficulty = env("SS2_BOSSES_DIFFICULTY");
    Driver::start_with(level, chapter.as_deref(), |a, _| {
        if let Some(name) = &difficulty
            && let Some(chosen) = ss2_game::difficulty::Difficulty::ALL
                .iter()
                .find(|d| format!("{d:?}").eq_ignore_ascii_case(name))
        {
            a.game.gameplay.difficulty = *chosen;
        }
        a.pending_team = (1..players)
            .map(|n| {
                (
                    format!("guest{n}"),
                    ss2_game::campaign::carry::PlayerCarry {
                        health: 100,
                        ..Default::default()
                    },
                )
            })
            .collect();
    })
}

/// T09-873 (`probe`): is a boss with a hull of its own in the way of the ground puppets around it? Every few seconds, the
/// puppets that walk on the ground and stand inside the hull's circle of the widest body of the level.
fn probe(level: &str) {
    let Some(mut d) = start_driver(level) else {
        return;
    };
    d.refill_to_the_most();
    let cap = max_seconds().min(120.0);
    let mut next = 0.0;
    while d.time() < cap && d.on_level() {
        if d.time() >= next {
            next = d.time() + 5.0;
            let g = d.session().gameplay();
            let widest = g
                .alive_puppets()
                .filter(|p| p.present() && p.walks_on_ground())
                .max_by(|a, b| a.hull.radius.total_cmp(&b.hull.radius));
            if let Some(w) = widest {
                let inside: Vec<String> = g
                    .alive_puppets()
                    .filter(|p| p.entity != w.entity && p.present() && p.walks_on_ground())
                    .filter(|p| {
                        let (dx, dz) = (p.position.x - w.position.x, p.position.z - w.position.z);
                        (dx * dx + dz * dz).sqrt() < w.hull.radius + p.hull.radius + 20.0
                    })
                    .map(|p| {
                        let (dx, dz) = (p.position.x - w.position.x, p.position.z - w.position.z);
                        format!(
                            "{} at {:.0} m",
                            p.params_path.as_deref().map_or("?", short),
                            (dx * dx + dz * dz).sqrt()
                        )
                    })
                    .collect();
                let count = g
                    .alive_puppets()
                    .filter(|p| p.present() && p.walks_on_ground())
                    .count();
                println!(
                    "PROBE t={:.0}: widest ground body {} radius {:.0} (top {:.0}, bottom {:.0}) at {:.0?}, registered boss {}; {} ground puppets, {} inside its reach: {:?}",
                    d.time(),
                    w.params_path.as_deref().map_or("?", short),
                    w.hull.radius,
                    w.hull.top,
                    w.hull.bottom,
                    w.position,
                    g.boss().is_some_and(|(id, _)| id == w.entity),
                    count,
                    inside.len(),
                    &inside[..inside.len().min(8)]
                );
            }
        }
        if !d.frame() {
            break;
        }
    }
}

/// The level until the boss is registered; the bot and watch of its fight.
fn begin(level: &str) -> Option<(Driver, Watch, Bot)> {
    let mut d = start_driver(level)?;
    let (w, bot) = begin_on(&mut d, level);
    Some((d, w, bot))
}

/// [`begin`] on an app that is already on the level (T08-117: a hosted game with a guest).
pub(super) fn begin_on(d: &mut Driver, level: &str) -> (Watch, Bot) {
    d.refill_to_the_most();
    let mut w = Watch::new(level);
    let bot = Bot::new(level);
    // A pilot is hurt as a player is.
    d.top_up = bot.pilot.is_none();
    // What the arena puts into the player's hands.
    if let Some(p) = d.playing()
        && let Some(weapons) = p.weapons.as_ref()
    {
        let held: Vec<String> = ss2_game::weapon_data::player_weapon_indices()
            .filter(|i| weapons.owned().contains(*i))
            .map(|i| i.to_string())
            .collect();
        let ammo: Vec<String> = ss2_game::weapon_data::AmmoKind::ALL
            .iter()
            .map(|k| {
                format!(
                    "{k:?} {}/{}",
                    weapons.ammo().count(*k),
                    weapons.ammo().cap(*k)
                )
            })
            .collect();
        w.say(
            d,
            &format!(
                "START the player holds weapons {held:?}, current {:?}, ammunition {}",
                weapons.current(),
                ammo.join(", ")
            ),
        );
    }
    if bot.refill {
        d.arm();
    }
    if env("SS2_BOSSES_LOADOUT").as_deref() == Some("full") {
        give_everything(d);
    }
    (w, bot)
}

pub(super) fn max_seconds() -> f32 {
    env("SS2_BOSSES_MAX")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1500.0)
}

/// A bullet of `amount` from the player on the puppet `id`; its health after (0 once it is gone).
pub(super) fn hit_boss(d: &mut Driver, id: EntityId, point: Vec3, amount: f32) -> f32 {
    use ss2_game::projectile::{DamageHit, DamageType, TargetId};
    let gameplay = d.playing_mut().session.gameplay_mut();
    let wanted = TargetId(id.to_u64() + 1);
    let mut targets = gameplay.damage_targets_mut();
    if let Some(target) = targets.iter_mut().find(|t| t.target_id() == wanted) {
        target.receive_damage(DamageHit {
            impulse: None,
            amount,
            damage_type: DamageType::Piercing,
            dealer: ss2_game::play::PLAYER_TARGET,
            direction: Vec3::Z,
            point,
        });
    }
    drop(targets);
    d.session().gameplay().puppet(id).map_or(0.0, |p| p.health)
}

/// What is done to the fight at the `nth` change in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    /// Nothing: the fight as it goes.
    Nothing,
    /// The player dies.
    Die,
    /// The boss is hit with more than all its health.
    KillBoss,
    /// The player is put far out of the arena and left there.
    Leave,
    /// The boss is left with a sliver of health and the fight goes on: the bot's next shot kills it.
    Wound,
    /// A quick save, a load into a fresh app, and the fight goes on from there.
    SaveLoad,
    /// A second player joins.
    Join,
}

/// The boss as a line: what a bar, a script and a fight would show now.
pub(super) fn snapshot(d: &Driver) -> String {
    let g = d.session().gameplay();
    let boss = g.boss().and_then(|(id, _)| view_of(d, id));
    let bar = g.boss_bar().map(|(_, f)| (f * 100.0).round() as i32);
    let awaiting: Vec<String> = g
        .macros()
        .awaited_events()
        .iter()
        .filter(|(_, n)| !n.starts_with("Started") && !n.starts_with("Finished"))
        .take(6)
        .map(|(e, n)| format!("{n}@{}", g.entity_name(*e).unwrap_or("?")))
        .collect();
    let chapter = g
        .current_chapter()
        .and_then(|c| g.entity_name(c))
        .unwrap_or("-")
        .to_string();
    match boss {
        Some((_, at, health, max, alive, invulnerable, state, anim)) => format!(
            "boss {health:.0}/{max:.0} {} {} {state} {} at {at:.0?}; bar {bar:?}; chapter {chapter}; players {}, player {:.0}+{:.0} at {:.0?} (deaths {}), riding {}; awaiting {awaiting:?}",
            if alive { "alive" } else { "dead" },
            if invulnerable { "invulnerable" } else { "open" },
            anim.as_deref().unwrap_or("-"),
            d.session().player_count(),
            d.session().health(),
            d.session().armor(),
            d.session().feet(),
            d.session().deaths(),
            d.session().riding().is_some(),
        ),
        None => format!(
            "no boss; bar {bar:?}; chapter {chapter}; player {:.0}+{:.0} (deaths {}); awaiting {awaiting:?}",
            d.session().health(),
            d.session().armor(),
            d.session().deaths()
        ),
    }
}

/// How a fight ended.
struct Ended {
    /// Game seconds at which the boss died.
    died: Option<f32>,
    /// Game seconds at which the level was left.
    left: Option<f32>,
    /// What the next level was.
    next: Option<String>,
    /// How many changes the fight had.
    marks: usize,
}

/// A fight from the arena's start to the next level, with `action` done at its `nth` change.
fn play(level: &str, action: Action, nth: usize) -> Option<Ended> {
    let (mut d, mut w, mut bot) = begin(level)?;
    // T08-121 (`SS2_BOSSES_WAIT`): a death waits for the fire key, as in the game (this tool respawns at once).
    if env("SS2_BOSSES_WAIT").is_some() {
        d.playing_mut().session.set_respawn_on_fire(true);
    }
    let started = std::time::Instant::now();
    let cap = max_seconds();
    let mut dead_at: Option<f32> = None;
    let mut registered_at: Option<f32> = None;
    let mut done_at: Option<f32> = None;
    let mut reported = [false; 3];
    let mut deaths = 0;
    let mut saved_folder = None;
    while d.on_level() && d.time() < cap {
        if registered_at.is_none() && d.session().gameplay().boss().is_some() {
            registered_at = Some(d.time());
        }
        if dead_at.is_none() && w.alive == Some(false) {
            dead_at = Some(d.time());
        }
        if action != Action::Nothing
            && done_at.is_none()
            && w.marks.len() > nth
            && w.marks[nth].0 < d.time()
        {
            // The change is on the screen; now it happens.
            done_at = Some(d.time());
            w.say(
                &d,
                &format!(
                    "ACTION {action:?} at change {nth} ({}); before: {}",
                    w.marks[nth].1,
                    snapshot(&d)
                ),
            );
            match action {
                Action::Die => {
                    // Nothing outside hurts the player, so he is left at one point of health beside the boss (or in
                    // a ride at one point) until something kills him.
                    deaths = d.session().deaths();
                    d.refill = (1.0, 0.0);
                    let until = d.time() + 150.0;
                    let mut next_move = 0.0;
                    while d.time() < until && d.session().deaths() == deaths {
                        if let Some(ride) = d.session().riding() {
                            if let Some(r) = d.playing_mut().session.gameplay_mut().puppet_mut(ride)
                            {
                                r.health = 1.0;
                            }
                        } else if d.time() >= next_move
                            && let Some((id, ..)) = boss_view(&d)
                            && let Some(at) = d.session().gameplay().puppet(id).map(|p| p.position)
                        {
                            d.teleport(at + Vec3::new(8.0, 1.0, 0.0));
                            next_move = d.time() + 2.0;
                        }
                        if !d.frame() {
                            break;
                        }
                    }
                    w.say(
                        &d,
                        &format!(
                            "the player died: deaths {} -> {}",
                            deaths,
                            d.session().deaths()
                        ),
                    );
                    // The held fire key does not outlive a death: it is let go, so that the bot presses it again.
                    d.set_firing(false);
                    d.frame();
                    d.refill_to_the_most();
                }
                Action::KillBoss => {
                    if let Some((id, ..)) = boss_view(&d) {
                        let at = d
                            .session()
                            .gameplay()
                            .puppet(id)
                            .map(|p| p.aim_point())
                            .unwrap_or(Vec3::ZERO);
                        let after = hit_boss(&mut d, id, at, 1.0e9);
                        w.say(&d, &format!("the boss was hit for 1e9: health now {after}"));
                        for n in 0..4 {
                            let seen = d
                                .session()
                                .gameplay()
                                .puppet(id)
                                .map(|p| (p.alive, p.health));
                            let events = d.events.len();
                            w.say(&d, &format!("diagnostic frame {n}: puppet (alive, health) {seen:?}, {events} events"));
                            d.frame();
                        }
                    }
                }
                Action::Wound => {
                    if let Some((id, ..)) = boss_view(&d)
                        && let Some(p) = d.playing_mut().session.gameplay_mut().puppet_mut(id)
                    {
                        p.health = (p.max_health * 0.001).max(1.0);
                    }
                }
                Action::Leave => {
                    // Out of the arena, and left alone there for 40 s while the fight goes on without him.
                    let feet = d.session().feet();
                    d.teleport(feet + Vec3::new(3000.0, 200.0, 0.0));
                    d.set_firing(false);
                    let until = d.time() + 40.0;
                    while d.time() < until && d.on_level() {
                        let before = d.refill;
                        if !d.frame() {
                            break;
                        }
                        if d.playing().is_some() {
                            w.observe(&mut d, before);
                        }
                    }
                    w.say(
                        &d,
                        &format!("the player has been away for 40 s: {}", snapshot(&d)),
                    );
                }
                Action::SaveLoad => {
                    let folder = tempfile::tempdir().expect("a folder");
                    d.a.save_dir = Some(folder.path().to_path_buf());
                    d.a.quick_save();
                    crate::save_writer::flush();
                    let path = folder.path().join(crate::app::saves::QUICK_SAVE);
                    if path.is_file() {
                        if let Some(mut other) = start_driver(level) {
                            other.a.save_dir = Some(folder.path().to_path_buf());
                            other.a.refresh_continue();
                            match other.a.load_save(Some(path)) {
                                Ok(()) => {
                                    other.until_loaded();
                                    other.refill_to_the_most();
                                    other.wait(0.2);
                                    w.say(&other, &format!("LOADED: {}", snapshot(&other)));
                                    // The fight goes on in the loaded game; the clock starts again from the load.
                                    d = other;
                                    d.events.clear();
                                    w.shown_events = 0;
                                    w.next_log = 0.0;
                                    bot.place_until = 0.0;
                                    bot.best_at = 0.0;
                                    bot.best = f32::MAX;
                                    done_at = Some(0.0);
                                    reported = [false; 3];
                                    saved_folder = Some(folder);
                                }
                                Err(e) => eprintln!("the save does not load: {e}"),
                            }
                        }
                    } else {
                        w.say(&d, "quick save refused (a scene or a ride)");
                    }
                }
                Action::Join => {
                    let joined = d
                        .playing_mut()
                        .session
                        .seat_player(ss2_game::coop::PlayerSlot(1), "guest");
                    w.say(
                        &d,
                        &format!("a second player joins: seated {joined}; {}", snapshot(&d)),
                    );
                }
                Action::Nothing => {}
            }
        }
        if let Some(t) = done_at {
            for (i, after) in [1.0, 5.0, 20.0].into_iter().enumerate() {
                if !reported[i] && d.time() >= t + after {
                    reported[i] = true;
                    w.say(&d, &format!("AFTER {after} s: {}", snapshot(&d)));
                }
            }
        }
        if !bot.step(&mut d, &mut w) {
            break;
        }
    }
    d.set_firing(false);
    let _ = (deaths, &saved_folder);
    let left = (!d.on_level()).then(|| d.time());
    w.say(
        &d,
        &format!(
            "END boss registered at {registered_at:?}, dead at {dead_at:?}, level left {}, changes {}, wall {:.0} s; {}",
            !d.on_level(),
            w.marks.len(),
            started.elapsed().as_secs_f32(),
            snapshot(&d)
        ),
    );
    if let Some(p) = d.playing() {
        w.say(
            &d,
            &format!("statistics {:?}", p.session.level_statistics(0)),
        );
    }
    w.sum_up(&d);
    if let Some(mut pilot) = bot.pilot.take() {
        pilot.sum_up(&d, &mut w);
    }
    w.say(
        &d,
        &format!(
            "the player's ride was mended {} times (a stand-in for flying out of the way)",
            bot.mended
        ),
    );
    if d.playing().is_some() && !d.on_level() {
        d.run_until(30.0, |d| d.playing().is_none());
    }
    let mut next = None;
    // The end of the campaign (the Pyramid) loads no level: the game goes to the end sequence and the menu.
    if d.playing().is_none() && matches!(d.a.phase, Some(Phase::Loading(_))) {
        d.until_loaded();
        next = d.playing().map(|p| p.name.clone());
        w.say(&d, &format!("NEXT LEVEL {next:?}"));
    }
    Some(Ended {
        died: dead_at,
        left,
        next,
        marks: w.marks.len(),
    })
}

/// Stage `fight`: from the arena's start to the next level.
fn fight(level: &str) {
    if let Some(e) = play(level, Action::Nothing, 0) {
        eprintln!(
            "RESULT {level}: boss died at {:?} s, level left at {:?} s, next {:?}, {} changes",
            e.died, e.left, e.next, e.marks
        );
    }
}

/// Stage `pilot` (T09-877): the Transformer fought by a pilot, `SS2_BOSSES_TRIES` times with other seeds.
fn flights(level: &str) {
    let tries: u32 = env("SS2_BOSSES_TRIES")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    for n in 0..tries {
        pilot::TRY.store(n, std::sync::atomic::Ordering::Relaxed);
        eprintln!("======== pilot try {n}");
        if let Some(e) = play(level, Action::Nothing, 0) {
            eprintln!(
                "RESULT {level} pilot try {n}: boss died at {:?} s, level left at {:?} s, next {:?}",
                e.died, e.left, e.next
            );
        }
    }
}

/// A stage that does `action` at each change of the fight in turn.
fn at_every_change(level: &str, action: Action) {
    // T08-121: `SS2_BOSSES_NTH` does it at that change only, without the fight before to count them.
    let nths: Vec<usize> = match env("SS2_BOSSES_NTH").and_then(|n| n.parse().ok()) {
        Some(n) => vec![n],
        None => {
            let Some(first) = play(level, Action::Nothing, 0) else {
                return;
            };
            (0..first.marks).collect()
        }
    };
    for &nth in &nths {
        eprintln!(
            "======== {level}: {action:?} at change {nth} of {}",
            nths.len()
        );
        if let Some(e) = play(level, action, nth) {
            eprintln!(
                "RESULT {level} {action:?}@{nth}: boss died at {:?} s, level left at {:?} s, next {:?}",
                e.died, e.left, e.next
            );
        }
    }
}

#[test]
#[ignore = "T09-873: data-gated, minutes, run by hand with SS2_BOSSES"]
fn every_boss_fight() {
    let bosses = chosen();
    if bosses.is_empty() {
        return;
    }
    let _ = ss2_testkit::require_game_data!();
    let stage = env("SS2_BOSSES_STAGE").unwrap_or_else(|| "fight".into());
    for (name, level) in bosses {
        eprintln!("======== {name} ({level}), stage {stage}");
        match stage.as_str() {
            "list" => eprintln!("{name}: {level}"),
            "fight" => fight(level),
            "death" => at_every_change(level, Action::Die),
            "scene" => at_every_change(level, Action::Wound),
            "hit" => at_every_change(level, Action::KillBoss),
            "leave" => at_every_change(level, Action::Leave),
            "wound" => at_every_change(level, Action::Wound),
            "save" => at_every_change(level, Action::SaveLoad),
            "join" => at_every_change(level, Action::Join),
            "probe" => probe(level),
            "pilot" => flights(level),
            other => eprintln!("no stage {other}"),
        }
    }
}
