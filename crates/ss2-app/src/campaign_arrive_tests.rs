//! Whether every enemy a level sends gets to the player (roadmap T09-870). Each level is loaded by
//! the app and its scripts are led from one thing they wait for to the next: a player who cannot
//! die and does not shoot is put into the area a script waits for, what else it waits for of him is
//! reported to it, and he stands there while the enemies come. Every enemy is followed from its
//! first moment: when it saw him, how near it came, when it first attacked, how long it stood
//! still, whether a shot of his could meet it, whether it was gone by itself. One that did its part
//! is taken away, and so is one that had its time, so that the script goes on. What did not arrive
//! is told with what it was doing. It judges little: somebody reads it beside the enemy's files.
//! How to start it: `docs/SCENARIOS.md`. Needs the game data; what it prints is game content and
//! stays out of the repository.

use super::*;
use ss2_game::entities::{Alignment, GameplayWorld, PuppetRuntime};
use ss2_game::foe::Foe;
use ss2_game::hull;
use ss2_game::projectile::{DamageHit, DamageTarget, DamageType};
use ss2_game::senses::Sensitivity;
use ss2_game::triggers::GameEvent;
use ss2_physics::query::QueryWorld;
use ss2_world::nav::NavGraph;
use std::collections::{BTreeMap, BTreeSet};

/// Frames between two looks at the enemies.
const EVERY: u64 = 6;
/// Seconds between two looks.
const LOOK: f32 = EVERY as f32 / 60.0;
/// How near an enemy without an attack must come to have arrived, metres.
const NEAR: f32 = 5.0;
/// Seconds an enemy that did its part goes on.
const GOES_ON: f32 = 1.5;
/// An enemy that stays within this far of a spot stands there, metres.
const SPOT: f32 = 1.0;
/// Seconds after which the player goes to look for an enemy that never saw him, or that cannot get
/// on and that he cannot see.
const HUNTED: f32 = 12.0;
/// An enemy that is less than this from where it was [`HUNTED`] seconds ago hangs, metres.
const GETS_ON: f32 = 8.0;
/// A new chapter whose place is farther than this from the player begins there, metres.
const ELSEWHERE: f32 = 60.0;
/// The step up between two places of the mesh the player gets over with a jump, metres.
pub(super) const HE_CLIMBS: f32 = 1.8;
/// How many of one spawner's enemies are followed; the rest go at once.
const OF_ONE: usize = 12;
/// How near the player must be for an enemy the level itself placed to be asked for.
const PLACED: f32 = 45.0;

/// What can be asked of the tool from outside.
struct Asks {
    /// Seconds each enemy has.
    seconds: f32,
    /// How far on the player goes when a wave has begun, metres.
    further: f32,
    /// Seconds of play for one start.
    most: f32,
    /// Only the enemies whose file or spawner has this in its name are told, with their way.
    trace: Option<String>,
    /// Where the player stays while enemies are about, whatever else the tool would do.
    stand: Option<Vec3>,
}

/// What one enemy did.
struct Track {
    kind: String,
    source: String,
    /// The scripts wait for its spawner's dead.
    awaited: bool,
    placed: bool,
    chapter: String,
    /// Seconds it has been asked for.
    age: f32,
    born: Vec3,
    player: Vec3,
    saw: Option<f32>,
    attacked: Option<f32>,
    near: f32,
    /// Seconds a shot of the player's could have met it.
    open: f32,
    anchor: Vec3,
    still: f32,
    longest: (f32, Vec3, String),
    /// Seconds since it did its part.
    done: Option<f32>,
    told: bool,
    /// The player went to look for it, from how near.
    hunted: Option<f32>,
    at: Vec3,
    /// Its body is in the level's walls.
    inside: bool,
    /// Its foe is one of its own.
    feud: bool,
    /// The level tells it to do nothing until something wakes it, or ties it to a spot.
    bound: Option<&'static str>,
    /// Where it was at each look.
    way: Vec<Vec3>,
}

impl Track {
    /// It has a foe, did nothing to him, and got nowhere for a while.
    fn hangs(&self) -> bool {
        let looks = (HUNTED / LOOK) as usize;
        self.saw.is_some()
            && self.attacked.is_none()
            && self.near > NEAR
            && self.way.len() > looks
            && flat(self.way[self.way.len() - 1 - looks], self.at) < GETS_ON
    }
}

pub(super) fn file_name(path: Option<&str>) -> String {
    let path = path.unwrap_or("?");
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.split('.').next().unwrap_or(file).to_owned()
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    city::flat(a, b)
}

pub(super) fn level_filter() -> QueryFilter {
    QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    }
}

/// Whether nothing of the level stands between `from` and `to`, but for the last `slack` metres.
pub(super) fn sees(world: &QueryWorld, from: Vec3, to: Vec3, slack: f32) -> bool {
    let line = to - from;
    Ray::new(from, line)
        .and_then(|ray| world.raycast(&ray, line.length(), &level_filter()))
        .is_none_or(|hit| hit.distance > line.length() - slack)
}

/// The floor under `at`, at most `down` below it.
fn floor_under(world: &QueryWorld, at: Vec3, down: f32) -> Option<Vec3> {
    let ray = Ray::new(at, Vec3::NEG_Y)?;
    let hit = world.raycast(&ray, down, &level_filter())?;
    (hit.normal.y > 0.6).then(|| at - Vec3::Y * (hit.distance - 0.05))
}

/// What `p` is doing, for the reader.
pub(super) fn doing(p: &PuppetRuntime) -> String {
    let band = p
        .brain
        .as_ref()
        .and_then(|b| p.blackboard.band.and_then(|band| b.def.area_name(band)))
        .unwrap_or("-");
    let state = p.brain.as_ref().and_then(|b| {
        let state = b.def.states.get(usize::from(p.blackboard.state));
        state.map(|s| s.name.clone())
    });
    let foe = match p.blackboard.foe {
        None => "no foe",
        Some(Foe::Player(_)) => "player",
        Some(_) => "other foe",
    };
    let nav = if p.nav.is_navigating() {
        "way"
    } else if p.nav.is_failed() {
        "NO WAY"
    } else {
        "-"
    };
    format!(
        "{:?} {foe} seen {} {}/{band} {:?} nav {nav} {:?} plans {} fails {} steer {:?} {}/{} ground {:?} {:?} {:?} refused {} act {:?} patrol {} rising {} ko {:?}",
        p.ai.phase,
        p.blackboard.foe_seen_on_last_test,
        state.unwrap_or_default(),
        p.blackboard.mover,
        p.nav.last_failure(),
        p.nav.plans(),
        p.nav.failures(),
        p.steer.mode(),
        p.steer.feeler_count(),
        p.steer.deblock_count(),
        p.ground.footing(),
        p.ground.last_refusal(),
        p.ground.last_no_climb(),
        p.ground.refused(),
        p.actions.animation(),
        p.patrol.is_patrolling(),
        p.in_the_air(),
        p.ko,
    )
}

/// What stands apart in the enemy's record: why it may have a right to stay where it is.
pub(super) fn rights(p: &PuppetRuntime) -> String {
    let mut out = format!("{:?}", p.senses.sensitivity);
    if p.senses.allowed_moving_range >= 0.0 {
        out += &format!(" ties {:.0}", p.senses.allowed_moving_range);
    }
    for (is, word) in [
        (p.fixed_mount, "mount"),
        (p.passive, "passive"),
        (!p.legged, "no legs"),
        (format!("{:?}", p.medium()) == "Air", "flies"),
        (p.nav.settings.disabled, "no nav"),
        (p.invulnerable, "invulnerable"),
    ] {
        if is {
            out += " ";
            out += word;
        }
    }
    out
}

/// The word for an enemy that the level itself keeps where it is.
fn bound(p: &PuppetRuntime) -> Option<&'static str> {
    let deaf = matches!(
        p.senses.sensitivity,
        Sensitivity::DeadHorse | Sensitivity::DamageOnly | Sensitivity::DamageAndSense
    );
    if deaf || p.invulnerable {
        Some("ASLEEP")
    } else {
        (0.0..NEAR)
            .contains(&p.senses.allowed_moving_range)
            .then_some("TIED")
    }
}

/// Take `id` and who rides on it out of the fight, as shot dead.
pub(super) fn kill(d: &mut Driver, id: EntityId) {
    let session = &mut d.playing_mut().session;
    let mut all = vec![id];
    all.extend(session.gameplay().riders_of(id));
    for id in all {
        let Some(body) = session.gameplay_mut().puppet_mut(id) else {
            continue;
        };
        // Away from the others: many burst as they die.
        body.position.y += 300.0;
        let target = body.target_id();
        for body in session.gameplay_mut().damage_targets_mut() {
            if body.target_id() == target {
                let point = body.position();
                body.receive_damage(DamageHit {
                    impulse: None,
                    amount: i32::MAX as f32,
                    damage_type: DamageType::Piercing,
                    dealer: ss2_game::play::PLAYER_TARGET,
                    direction: Vec3::NEG_Z,
                    point,
                });
            }
        }
    }
}

struct Ghost<'a> {
    d: Driver,
    level: String,
    nav: NavGraph,
    asks: &'a Asks,
    tracks: BTreeMap<EntityId, Track>,
    /// Those of whom there were enough already.
    extra: BTreeSet<EntityId>,
    of: BTreeMap<EntityId, usize>,
    tried: BTreeSet<(EntityId, String)>,
    chapters: BTreeSet<String>,
    /// When a new enemy came last, or something was asked.
    news: f32,
    /// Where the player came from, and whether he went further in this wave.
    before: Vec3,
    went: bool,
    /// The chapter at the last look.
    current: Option<EntityId>,
    /// Verdicts and how often.
    sums: BTreeMap<String, usize>,
}

impl Ghost<'_> {
    fn g(&self) -> &GameplayWorld {
        self.d.session().gameplay()
    }

    fn name(&self, id: EntityId) -> String {
        format!("{}#{}", self.g().entity_name(id).unwrap_or("?"), id.index())
    }

    fn chapter(&self) -> String {
        let g = self.g();
        let current = g.current_chapter().and_then(|c| g.entity_name(c));
        current.unwrap_or("-").to_owned()
    }

    fn awaited(&self, spawner: EntityId) -> bool {
        self.g()
            .macros()
            .awaited_events()
            .iter()
            .any(|(id, event)| *id == spawner && event.ends_with("Killed"))
    }

    /// Look at every enemy.
    fn look(&mut self) {
        let chapter = self.chapter();
        self.chapters.insert(chapter.clone());
        let current = self.g().current_chapter();
        if current != self.current {
            let place = current.and_then(|c| self.g().chapter_position(c));
            let far = place.map_or(0.0, |at| at.distance(self.d.session().feet()));
            if self.current.is_some() && far > ELSEWHERE {
                eprintln!("CHAPTER {chapter} begins {far:.0} m from the player, who goes there");
                self.d.teleport(place.expect("far") + Vec3::Y * 0.05);
            }
            self.current = current;
        }
        // Nobody does anything while a camera plays.
        if self.g().current_camera().is_some() {
            self.news = self.d.time();
            return;
        }
        if let Some(stand) = self.asks.stand.filter(|_| self.left() > 0)
            && self.d.session().feet().distance(stand) > 3.0
        {
            self.d.teleport(stand);
        }
        let eye = self.d.session().camera().position;
        let feet = self.d.session().feet();
        let first = self.d.time() < 1.0;
        let now = self.d.time();
        let mut new = Vec::new();
        for p in self.g().alive_puppets().filter(|p| p.present()) {
            if p.alignment != Alignment::Evil || p.passive {
                continue;
            }
            if !self.tracks.contains_key(&p.entity) && !self.extra.contains(&p.entity) {
                new.push(p.entity);
            }
        }
        for id in new {
            let from = Some(self.g().spawner_of(id)).filter(|&s| s != EntityId::NULL);
            if let Some(from) = from {
                let count = self.of.entry(from).or_default();
                *count += 1;
                if *count > OF_ONE {
                    self.extra.insert(id);
                    self.kill(id);
                    self.news = now;
                    continue;
                }
            }
            let awaited = from.is_some_and(|s| self.awaited(s));
            let source = from.map_or_else(|| self.name(id), |s| self.name(s));
            let p = self.g().puppet(id).expect("just seen");
            let track = Track {
                kind: format!(
                    "{}|{}",
                    file_name(p.params_path.as_deref()),
                    file_name(p.behavior_path.as_deref())
                ),
                source,
                awaited,
                placed: from.is_none() && first,
                chapter: chapter.clone(),
                age: 0.0,
                born: p.position,
                player: feet,
                saw: None,
                attacked: None,
                near: f32::MAX,
                open: 0.0,
                anchor: p.position,
                still: 0.0,
                longest: (0.0, p.position, String::new()),
                done: None,
                told: false,
                hunted: None,
                at: p.position,
                inside: false,
                feud: false,
                bound: None,
                way: Vec::new(),
            };
            if from.is_some() {
                self.news = now;
            }
            self.tracks.insert(id, track);
        }
        let ids: Vec<EntityId> = self.tracks.keys().copied().collect();
        for id in ids {
            let mut end = None;
            {
                let world = self.d.session().collision_world();
                let g = self.d.session().gameplay();
                let track = self.tracks.get_mut(&id).expect("listed");
                if track.told {
                    continue;
                }
                let Some(p) = g.puppet(id).filter(|p| p.alive) else {
                    self.finish(id, true);
                    continue;
                };
                if p.hidden {
                    continue;
                }
                let far = flat(p.position, feet);
                if track.placed {
                    if track.age == 0.0 && far > PLACED && p.blackboard.foe.is_none() {
                        continue;
                    }
                    if track.age == 0.0 {
                        (track.born, track.player) = (p.position, feet);
                        track.chapter.clone_from(&chapter);
                        self.news = now;
                    }
                }
                track.age += LOOK;
                track.at = p.position;
                track.inside = p.walks_on_ground()
                    && hull::overlaps(world, &p.hull, 0.5, hull::MIN_BAND, p.position, 0.1)
                        == Some(true);
                track.feud = !matches!(p.blackboard.foe, None | Some(Foe::Player(_)));
                track.bound = bound(p);
                track.way.push(p.position);
                if track.saw.is_none() && p.blackboard.foe.is_some() {
                    track.saw = Some(track.age);
                }
                if track.attacked.is_none() && p.actions.is_attacking() {
                    track.attacked = Some(track.age);
                }
                let aim = p.shoot_target();
                track.near = track.near.min(p.position.distance(feet));
                let slack = p.hull.radius.max(0.5);
                if aim.distance(eye) < 120.0 && sees(world, eye, aim, slack) {
                    track.open += LOOK;
                }
                if flat(p.position, track.anchor) > SPOT
                    || (p.position.y - track.anchor.y).abs() > 2.0 * SPOT
                    || p.actions.is_attacking()
                {
                    track.anchor = p.position;
                    track.still = 0.0;
                } else {
                    track.still += LOOK;
                    if track.still > track.longest.0 {
                        track.longest = (track.still, p.position, String::new());
                        if track.still > 3.0 {
                            track.longest.2 = doing(p);
                        }
                    }
                }
                if let Some(trace) = &self.asks.trace
                    && (track.source.contains(trace.as_str())
                        || track.kind.contains(trace.as_str()))
                    && ((track.age / LOOK).round() as u32).is_multiple_of(5)
                {
                    eprintln!(
                        "  TRACE {:.1} {} #{} {:.2} player {:.1} far {far:.1} v {:.1} way {:?} {}",
                        track.age,
                        track.kind,
                        id.index(),
                        p.position,
                        feet,
                        p.velocity.length(),
                        p.nav.path().map(|(w, i)| (w.get(i).copied(), w.len() - i)),
                        doing(p)
                    );
                }
                let part = (track.attacked.is_some() || track.near < NEAR) && track.open > 0.5;
                if part {
                    let since = track.done.get_or_insert(0.0);
                    *since += LOOK;
                    if *since > GOES_ON {
                        end = Some(());
                    }
                }
                if track.age >= self.asks.seconds {
                    end = Some(());
                }
            }
            if end.is_some() {
                self.finish(id, false);
                self.kill(id);
                self.news = now;
            }
        }
    }

    /// Tell what became of `id`.
    fn finish(&mut self, id: EntityId, gone: bool) {
        let track = &self.tracks[&id];
        if track.placed && track.age == 0.0 {
            if let Some(track) = self.tracks.get_mut(&id) {
                track.told = true;
            }
            return;
        }
        let arrived = track.attacked.is_some() || track.near < NEAR;
        let verdict = match (gone, arrived, track.saw.is_some()) {
            (true, true, _) => "ok-died",
            (true, false, _) if track.age < 0.5 => "BRIEF",
            (true, false, _) => "GONE",
            (false, true, _) if track.open > 0.5 => "ok",
            (false, true, _) => "UNSEEN",
            (false, false, _) if track.bound.is_some() => track.bound.expect("just asked"),
            (false, false, false) => "BLIND",
            (false, false, true) if track.feud => "FEUD",
            (false, false, true) if track.hangs() => "HANGS",
            (false, false, true) => "COMES",
        };
        let ok = verdict.starts_with("ok");
        *self.sums.entry(verdict.to_owned()).or_default() += 1;
        let mut text = format!(
            "ARRIVE {} {}/{} {} from {}{}{}{} born {:.1} player {:.1} ({:.0} m) end {:.1} ({:.0} m) saw {:?} near {:.1} attacked {:?} open {:.1} age {:.1} stood {:.1} at {:.1}",
            verdict,
            self.level,
            track.chapter,
            track.kind,
            track.source,
            if track.awaited { " AWAITED" } else { "" },
            if track.placed { " placed" } else { "" },
            if track.hunted.is_some() {
                " hunted"
            } else {
                ""
            },
            track.born,
            track.player,
            track.born.distance(track.player),
            track.at,
            track.at.distance(self.d.session().feet()),
            track.saw,
            track.near,
            track.attacked,
            track.open,
            track.age,
            track.longest.0,
            track.longest.1,
        );
        if track.inside {
            text += " IN A WALL";
        }
        if gone && let Some(by) = self.g().puppet(id).and_then(PuppetRuntime::last_hurt_by) {
            let killer = self.g().alive_puppets().find(|p| p.target_id() == by);
            let killer = killer.map(|p| (file_name(p.params_path.as_deref()), p.alignment));
            text += &format!(" killed by {by:?} {killer:?}");
        }
        if !ok && let Some(p) = self.g().puppet(id) {
            text += &format!("\n    rights {}", rights(p));
            text += &format!("\n    stood {}", track.longest.2);
            text += &format!("\n    now {}", doing(p));
            text += &format!("\n    {}", self.reached_from(p));
        }
        eprintln!("{text}");
        if let Some(track) = self.tracks.get_mut(&id) {
            track.told = true;
        }
    }

    /// The way on the mesh from the player to each of its nodes, metres; `None` where he cannot
    /// walk to, dropping where he likes.
    fn ways(&self) -> Vec<Option<f32>> {
        let nodes = &self.nav.mesh().nodes;
        let middle = |i: usize| {
            let (x, z) = nodes[i].center_xz();
            Vec3::new(x, nodes[i].height_at(x, z), z)
        };
        let mut ways = vec![None; nodes.len()];
        // Off the mesh (on a crate, at a gun behind a parapet) he starts from the nearest part of it.
        let feet = self.d.session().feet();
        let nearest = || {
            let far = |&i: &usize| middle(i).distance(feet);
            (0..nodes.len()).min_by(|a, b| far(a).total_cmp(&far(b)))
        };
        let Some(start) = self.nav.node_at(feet).or_else(nearest) else {
            return ways;
        };
        ways[start] = Some(0.0);
        let mut queue = std::collections::VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            let so_far = ways[at].expect("queued");
            for link in &nodes[at].links {
                let (to, x, z) = (link.target as usize, link.point.x, link.point.z);
                if ways[to].is_none()
                    && nodes[to].height_at(x, z) - nodes[at].height_at(x, z) < HE_CLIMBS
                {
                    ways[to] = Some(so_far + middle(at).distance(middle(to)));
                    queue.push_back(to);
                }
            }
        }
        ways
    }

    /// From how many places the player can walk to a shot meets `p`, and how far the nearest is.
    fn reached_from(&self, p: &PuppetRuntime) -> String {
        let world = self.d.session().collision_world();
        let aim = p.shoot_target();
        let (mut places, mut nearest) = (0, f32::MAX);
        for (node, way) in self.nav.mesh().nodes.iter().zip(self.ways()) {
            let (x, z) = node.center_xz();
            let at = Vec3::new(x, node.height_at(x, z), z);
            if let Some(way) = way
                && flat(at, aim) < 60.0
                && sees(world, at + Vec3::Y * 1.7, aim, p.hull.radius.max(0.5))
            {
                places += 1;
                nearest = nearest.min(way);
            }
        }
        let hull = &p.hull;
        let island = self.island(p);
        format!(
            "SHOT FROM {places} places, the nearest {nearest:.0} m of walking away; hull r {:.2} reach {:.2} top {:.1}; {island}",
            hull.radius, hull.reach, hull.top
        )
    }

    /// The part of the mesh `p` stands on: how big it is, and whether a way of its leads to the
    /// player.
    fn island(&self, p: &PuppetRuntime) -> String {
        let limits = p.nav.settings.limits(p.motion.as_ref());
        let feet = self.d.session().feet();
        let node = |at: Vec3| {
            self.nav.node_at(at).map(|n| {
                let up = at.y - self.nav.mesh().nodes[n].height_at(at.x, at.z);
                format!("{n} {up:.1} m under him")
            })
        };
        let way = self
            .nav
            .find_waypoints(p.position, feet, limits.down, limits.up);
        format!(
            "node {:?}, player node {:?}, way {:?}, steps {:.1}/{:.1}",
            node(p.position),
            node(feet),
            way.map(|w| w.len()),
            limits.up,
            limits.down
        )
    }

    fn kill(&mut self, id: EntityId) {
        kill(&mut self.d, id);
    }

    /// The enemies that are still followed.
    fn left(&self) -> usize {
        let on = |t: &&Track| !t.told && !(t.placed && t.age == 0.0);
        self.tracks.values().filter(on).count()
    }

    /// Go on until nobody is followed and nothing new came for `quiet` seconds.
    fn watch(&mut self, quiet: f32, end: f32) {
        loop {
            if !self.d.frame() || !self.d.on_level() {
                return;
            }
            if self.d.frames.is_multiple_of(EVERY) {
                self.look();
                if self.asks.stand.is_none() {
                    self.go_further();
                    self.hunt();
                }
            }
            let now = self.d.time();
            if now > end || (self.left() == 0 && now - self.news > quiet) {
                return;
            }
        }
    }

    /// Go near one of those that never saw the player, to a place from which he sees it if there is
    /// one.
    fn hunt(&mut self) {
        // One after another: each has the same time from then on.
        let hunting = |t: &Track| !t.told && t.hunted.is_some() && t.age < HUNTED;
        if self.tracks.values().any(hunting) {
            return;
        }
        let lost = |t: &Track| {
            !t.told
                && t.hunted.is_none()
                && t.attacked.is_none()
                && t.age > HUNTED
                && (t.saw.is_none() || t.hangs() && t.open < 1.0)
        };
        let Some(id) = self.tracks.iter().find(|(_, t)| lost(t)).map(|(&id, _)| id) else {
            return;
        };
        let feet = self.d.session().feet();
        let Some(p) = self.g().puppet(id) else {
            return;
        };
        let (aim, slack) = (p.shoot_target(), p.hull.radius.max(0.5));
        let world = self.d.session().collision_world();
        let mut best: Option<(f32, Vec3)> = None;
        for (node, way) in self.nav.mesh().nodes.iter().zip(self.ways()) {
            let (x, z) = node.center_xz();
            let at = Vec3::new(x, node.height_at(x, z) + 0.05, z);
            let far = at.distance(aim);
            if far > 90.0 {
                continue;
            }
            let mut cost = (far - 18.0).abs();
            if way.is_none() {
                cost += 200.0;
            }
            if !sees(world, at + Vec3::Y * 1.7, aim, slack) {
                cost += 100.0;
            }
            if best.is_none_or(|(b, _)| cost < b) {
                best = Some((cost, at));
            }
        }
        let to = best.map(|(_, at)| at);
        let near = to.map_or(f32::MAX, |to| to.distance(aim));
        let track = self.tracks.get_mut(&id).expect("listed");
        track.hunted = Some(near);
        if let Some(to) = to.filter(|_| near < aim.distance(feet)) {
            (track.age, track.near) = (LOOK, f32::MAX);
            track.way.clear();
            track.player = to;
            track.born = aim;
            // The others near by get their time as well.
            for other in self.tracks.values_mut() {
                if lost(other) && other.at.distance(aim) < 25.0 {
                    (other.age, other.near) = (LOOK, f32::MAX);
                    other.way.clear();
                    (other.player, other.born) = (to, other.at);
                    other.hunted = Some(other.at.distance(to));
                }
            }
            self.went = true;
            self.d.teleport(to);
        }
    }

    /// Once in a wave: on along the way he came.
    fn go_further(&mut self) {
        let on = self.tracks.values().any(|t| !t.told && t.age > 0.9);
        if self.went || self.asks.further <= 0.0 || !on {
            return;
        }
        self.went = true;
        let feet = self.d.session().feet();
        let came = feet - self.before;
        let way = Vec3::new(came.x, 0.0, came.z).normalize_or_zero();
        let mut best: Option<(f32, Vec3)> = None;
        for (node, long) in self.nav.mesh().nodes.iter().zip(self.ways()) {
            let (x, z) = node.center_xz();
            let at = Vec3::new(x, node.height_at(x, z), z);
            let far = flat(at, feet);
            if far < 0.6 * self.asks.further
                || far > 1.4 * self.asks.further
                || long.is_none_or(|long| long > 2.0 * self.asks.further)
            {
                continue;
            }
            let on = (at - feet).normalize_or_zero().dot(way);
            if best.is_none_or(|(b, _)| on > b) {
                best = Some((on, at));
            }
        }
        if let Some((_, at)) = best {
            self.d.teleport(at + Vec3::Y * 0.05);
        }
    }

    /// Where a player stands to touch the area `id`.
    fn place_in(&self, id: EntityId) -> Option<Vec3> {
        let (_, area) = self.g().trigger_areas().find(|(a, _)| *a == id)?;
        let world = self.d.session().collision_world();
        let touches = |feet: Vec3| {
            area.touches(&ss2_game::triggers::Toucher::player(
                ss2_game::entities::player_entity_id(0),
                &ss2_game::player_hull::PlayerHull::standing(feet),
            ))
        };
        let mut best: Option<(f32, Vec3)> = None;
        let mut offer = |at: Vec3| {
            if touches(at) {
                let mut far = at.distance(area.position);
                // Where the mesh is he can walk; elsewhere it may be the top of a tree.
                let node = self
                    .nav
                    .node_at(at)
                    .map(|n| self.nav.mesh().nodes[n].height_at(at.x, at.z));
                if node.is_none_or(|y| (y - at.y).abs() > 0.8) {
                    far += 1000.0;
                }
                if best.is_none_or(|(b, _)| far < b) {
                    best = Some((far, at));
                }
            }
        };
        for i in -4..=4 {
            for k in -4..=4 {
                for up in [0.5, 2.0, 6.0, 15.0] {
                    let side = area.radius.max(1.0) * 0.25;
                    let at = area.position + Vec3::new(i as f32 * side, up, k as f32 * side);
                    if let Some(floor) = floor_under(world, at, up + 15.0) {
                        offer(floor);
                    }
                }
            }
        }
        for node in &self.nav.mesh().nodes {
            let (x, z) = node.center_xz();
            offer(Vec3::new(x, node.height_at(x, z) + 0.05, z));
        }
        Some(best.map_or(area.position, |(_, at)| at))
    }

    /// Do the next thing the scripts wait for; `false` if there is none.
    fn go_on(&mut self) -> bool {
        let feet = self.d.session().feet();
        let g = self.g();
        let mut goals: Vec<(f32, EntityId, String)> = Vec::new();
        for (id, event) in g.macros().awaited_events() {
            if self.tried.contains(&(id, event.clone())) {
                continue;
            }
            let of_him = matches!(
                event.as_str(),
                "Activated"
                    | "CustomDetection"
                    | "EnteredArea"
                    | "Entered"
                    | "Picked"
                    | "OnePicked"
                    | "GroupPicked"
                    | "AllPicked"
                    | "Used"
                    | "BeenTaken"
                    | "BeenThrown"
                    | "Destroyed"
                    | "Broken"
                    | "Damaged"
                    | "AllRidersSittingInRide"
                    | "NewRider"
                    | "StartedRiding"
            );
            let alive = g.puppet(id).is_some();
            if !of_him || (alive && event == "Damaged") {
                continue;
            }
            let at = g.entity_position(id).unwrap_or(feet);
            goals.push((at.distance(feet), id, event));
        }
        goals.sort_by(|a, b| {
            (a.0, a.1, &a.2)
                .partial_cmp(&(b.0, b.1, &b.2))
                .expect("finite")
        });
        let Some((far, id, event)) = goals.into_iter().next() else {
            return false;
        };
        eprintln!(
            "GOAL t={:.0} {}/{} {event}@{} {far:.0} m off",
            self.d.time(),
            self.level,
            self.chapter(),
            self.name(id)
        );
        self.before = feet;
        self.went = false;
        let area = self.g().trigger_areas().any(|(a, _)| a == id);
        let seen = format!("{event}@{}", self.g().entity_name(id).unwrap_or("?"));
        self.tried.insert((id, event.clone()));
        let told = self.d.events.len();
        let to = if area {
            self.place_in(id)
        } else {
            let world = self.d.session().collision_world();
            self.g()
                .entity_position(id)
                .and_then(|at| floor_under(world, at + Vec3::Y, 6.0))
        };
        if let Some(to) = to {
            self.d.teleport(to);
        }
        for _ in 0..30 {
            if !self.d.frame() || !self.d.on_level() {
                return true;
            }
        }
        if !self.d.events[told..].iter().any(|(_, e)| *e == seen) {
            // A thing done with the keys, or a place the tool could not find: say it was done.
            eprintln!("     told");
            let event = GameEvent::Named {
                name: event,
                object: Some(id),
            };
            self.d
                .playing_mut()
                .session
                .gameplay_mut()
                .send_event_after(event, 0.0);
        }
        self.news = self.d.time();
        true
    }

    /// Stand before an enemy the level placed that nobody came near yet; `false` if there is none.
    fn visit(&mut self) -> bool {
        let next = self
            .tracks
            .iter()
            .find(|(_, t)| t.placed && !t.told && t.age == 0.0)
            .map(|(&id, _)| id);
        let Some(id) = next else {
            return false;
        };
        let Some(at) = self
            .g()
            .puppet(id)
            .filter(|p| p.present())
            .map(|p| p.position)
        else {
            self.tracks.get_mut(&id).expect("listed").told = true;
            return true;
        };
        let mut best: Option<(f32, Vec3)> = None;
        for node in &self.nav.mesh().nodes {
            let (x, z) = node.center_xz();
            let to = Vec3::new(x, node.height_at(x, z) + 0.05, z);
            let off = (flat(to, at) - 15.0).abs() + (to.y - at.y).abs();
            if best.is_none_or(|(b, _)| off < b) {
                best = Some((off, to));
            }
        }
        self.before = self.d.session().feet();
        self.went = true;
        let to = best.map_or(at + Vec3::Y, |(_, to)| to);
        self.d.teleport(to);
        let track = self.tracks.get_mut(&id).expect("listed");
        track.age = LOOK;
        (track.born, track.player) = (at, to);
        self.news = self.d.time();
        true
    }

    fn run(&mut self) {
        self.watch(3.0, self.asks.most);
        while self.d.on_level() && self.d.time() < self.asks.most {
            if !self.go_on() {
                // A script may only be counting seconds.
                let news = self.news;
                let until = self.d.time() + 12.0;
                self.watch(12.0, until.min(self.asks.most));
                if !self.d.on_level() {
                    break;
                }
                if self.news > news || self.left() > 0 {
                    self.watch(3.0, self.asks.most);
                } else if !self.go_on() && !self.visit() {
                    break;
                }
            }
            self.watch(3.0, self.asks.most);
        }
    }
}

/// `SS2_ARRIVE_LEVEL` names levels (commas) or `all`; `SS2_ARRIVE_PART=i/n` takes every n-th.
#[test]
fn every_enemy_arrives() {
    let (Ok(dir), Ok(asked)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_ARRIVE_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let number = |key: &str, or: f32| {
        let given = std::env::var(key).ok();
        given.and_then(|v| v.parse().ok()).unwrap_or(or)
    };
    let asks = Asks {
        seconds: number("SS2_ARRIVE_SECONDS", 40.0),
        further: number("SS2_ARRIVE_FURTHER", 0.0),
        most: number("SS2_ARRIVE_MOST", 900.0),
        trace: std::env::var("SS2_ARRIVE_TRACE").ok(),
        stand: std::env::var("SS2_ARRIVE_STAND").ok().map(|at| {
            let at: Vec<f32> = at.split(',').map(|n| n.parse().expect("x,y,z")).collect();
            Vec3::new(at[0], at[1], at[2])
        }),
    };
    let only = std::env::var("SS2_ARRIVE_CHAPTER").ok();
    for level in super::sweep::asked_levels(&dir, &asked, "SS2_ARRIVE_PART") {
        let began = Instant::now();
        let mut done: BTreeSet<String> = BTreeSet::new();
        let mut starts: Vec<Option<String>> = vec![only.clone()];
        let mut sums: BTreeMap<String, usize> = BTreeMap::new();
        let mut played = 0.0;
        while let Some(chapter) = starts.pop() {
            if chapter.as_ref().is_some_and(|c| done.contains(c)) {
                continue;
            }
            eprintln!("ARRIVE ==== {level} from {chapter:?}");
            let mut d = Driver::start_at(&level, chapter.as_deref()).expect("game data");
            d.refill_to_the_most();
            // `SS2_ARRIVE_DOORS` (T07-099): the doors as the app has them, and when each is first seen unlocked and open.
            let doors = std::env::var_os("SS2_ARRIVE_DOORS").is_some();
            if doors {
                d.solid_doors();
                d.door_log = Some(BTreeMap::new());
            }
            let g = d.session().gameplay();
            let chain: Vec<String> = g
                .chapter_chain()
                .into_iter()
                .filter_map(|id| g.entity_name(id).map(str::to_owned))
                .collect();
            let before = d.session().feet();
            let mut ghost = Ghost {
                d,
                level: level.clone(),
                nav: city::navigation(&level),
                asks: &asks,
                tracks: BTreeMap::new(),
                extra: BTreeSet::new(),
                of: BTreeMap::new(),
                tried: BTreeSet::new(),
                chapters: BTreeSet::new(),
                news: 0.0,
                before,
                went: false,
                current: None,
                sums: std::mem::take(&mut sums),
            };
            ghost.run();
            played += ghost.d.time();
            if doors && let Some(log) = ghost.d.door_log.take() {
                for (_, (unlocked, opened, what)) in log {
                    let time =
                        |t: Option<f32>| t.map_or("never".to_owned(), |t| format!("{t:.0} s"));
                    eprintln!(
                        "ARRIVE DOOR {level} from {chapter:?}: {what}: unlocked {}, open {}",
                        time(unlocked),
                        time(opened)
                    );
                }
            }
            eprintln!(
                "ARRIVE ran {:.0} s, chapters {:?}, on the level {}",
                ghost.d.time(),
                ghost.chapters,
                ghost.d.on_level()
            );
            done.extend(chapter);
            done.append(&mut ghost.chapters);
            sums = ghost.sums;
            if only.is_none() && starts.is_empty() {
                starts = chain
                    .into_iter()
                    .rev()
                    .filter(|c| !done.contains(c))
                    .map(Some)
                    .collect();
            }
        }
        eprintln!(
            "ARRIVE DONE {level}: {sums:?}, played {played:.0} s in {:.0} s",
            began.elapsed().as_secs_f32()
        );
    }
}
