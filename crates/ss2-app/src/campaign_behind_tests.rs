//! Whether anything a level's scripts wait for can be left behind (roadmap T09-876). Each level is
//! loaded by the app and run through by a player who cannot die and never shoots: he does the next
//! thing a script waits for wherever he can get to on foot, past the doors, fields and movers as
//! they stand at that moment, and leaves every enemy alive. When the level lets him no farther,
//! each living enemy that a script waits for is asked for: from every part of the level he may be
//! in now (a pit he can drop into and not leave is a part of its own), is there still a place from
//! which he can shoot it? If not, he is put into that part, and the enemy has longer than the time
//! after which the original gives up a lost enemy to come or to die by itself. One that does neither
//! holds the level for ever. What else a script waits for and he cannot get to is told as well.
//! It judges little: somebody reads it beside the level's scripts. How to start it:
//! `docs/SCENARIOS.md`. Needs the game data; what it prints is game content and stays out of the
//! repository.

use super::arrive::{HE_CLIMBS, doing, file_name, kill, level_filter, rights, sees};
use super::*;
use ss2_game::entities::{Alignment, BarrierMover, GameplayWorld, PuppetRuntime};
use ss2_game::triggers::GameEvent;
use ss2_physics::query::ColliderId;
use ss2_sim::World;
use ss2_world::nav::NavGraph;
use std::collections::{BTreeMap, BTreeSet};

/// Seconds an enemy has to do what it does before it is judged.
const SETTLES: f32 = 10.0;
/// How far a player shoots, metres.
const SHOOTS: f32 = 100.0;
/// His eyes over his feet, metres.
const EYES: f32 = 1.7;
/// A part of the level smaller than this is no place he stays in, square metres.
const PART: f32 = 25.0;
/// How far apart the places looked from in one node of the mesh are, metres.
const SPOTS: f32 = 6.0;
/// A drop deeper than this is no way, metres.
const DROPS: f32 = 60.0;
/// How many of one spawner's enemies are judged; the rest go at once.
const OF_ONE: usize = 12;

struct Asks {
    /// Seconds an enemy out of reach has to come.
    seconds: f32,
    /// Seconds of play for one start.
    most: f32,
    /// Say every goal, also the ones that went well.
    all: bool,
    /// Throw each enemy once, this far, as a blast or a ride would, metres; 0 for not at all.
    throw: f32,
}

/// What of the level's mesh does not change: where he can stand in each node, and the ways between
/// nodes that the mesh, made for the enemies, has no link for.
struct Ways {
    spots: Vec<Vec<Vec3>>,
    /// To which node, over which point of the edge.
    drops: Vec<Vec<(usize, Vec3)>>,
}

/// Where he can get to now.
struct Land {
    /// Metres of walking to each node.
    way: Vec<Option<f32>>,
    /// The part each node belongs to: within one he can go from anywhere to anywhere.
    part: Vec<Option<usize>>,
    parts: Vec<Part>,
    /// What stands in his way, and where.
    shut: BTreeMap<String, Vec3>,
}

struct Part {
    nodes: Vec<usize>,
    area: f32,
    /// The parts he can go on to, itself among them.
    on: BTreeSet<usize>,
}

struct Followed {
    since: f32,
    source: EntityId,
    judged: bool,
    thrown: bool,
}

struct Runner<'a> {
    d: Driver,
    level: String,
    nav: &'a NavGraph,
    ways: &'a Ways,
    asks: &'a Asks,
    seen: BTreeMap<EntityId, Followed>,
    of: BTreeMap<EntityId, usize>,
    tried: BTreeSet<(EntityId, String)>,
    chapters: BTreeSet<String>,
    /// Where each friend stood a second ago.
    friends: BTreeMap<EntityId, Vec<f32>>,
    sums: BTreeMap<String, usize>,
}

impl Ways {
    fn of(nav: &NavGraph) -> Self {
        let nodes = &nav.mesh().nodes;
        let spots = nodes
            .iter()
            .map(|n| {
                let along = |size: u16| {
                    let count = ((f32::from(size) / SPOTS).ceil() as usize).clamp(1, 8);
                    (0..count).map(move |i| f32::from(size) * (i as f32 + 0.5) / count as f32)
                };
                let mut spots = vec![n.center()];
                for dx in along(n.width) {
                    for dz in along(n.depth) {
                        let (x, z) = (n.x as f32 + dx, n.z as f32 + dz);
                        spots.push(Vec3::new(x, n.height_at(x, z), z));
                    }
                }
                spots
            })
            .collect();
        // The nodes by squares of 16 metres.
        let cell = |v: f32| (v / 16.0).floor() as i32;
        let mut grid: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        for (i, n) in nodes.iter().enumerate() {
            for cx in cell(n.x as f32)..=cell(n.x as f32 + f32::from(n.width)) {
                for cz in cell(n.z as f32)..=cell(n.z as f32 + f32::from(n.depth)) {
                    grid.entry((cx, cz)).or_default().push(i);
                }
            }
        }
        let mut drops = vec![Vec::new(); nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            let (x0, z0) = (n.x as f32, n.z as f32);
            let (w, d) = (f32::from(n.width), f32::from(n.depth));
            let mut edge = Vec::new();
            for (long, at) in [(w, 0), (w, 1), (d, 2), (d, 3)] {
                let count = (long / 3.0).ceil().max(1.0) as usize;
                for k in 0..count {
                    let s = long * (k as f32 + 0.5) / count as f32;
                    edge.push(match at {
                        0 => ((x0 + s, z0), (0.0, -1.0)),
                        1 => ((x0 + s, z0 + d), (0.0, 1.0)),
                        2 => ((x0, z0 + s), (-1.0, 0.0)),
                        _ => ((x0 + w, z0 + s), (1.0, 0.0)),
                    });
                }
            }
            for ((x, z), (ox, oz)) in edge {
                let up = n.height_at(x, z);
                let (bx, bz) = (x + 0.7 * ox, z + 0.7 * oz);
                let below = grid
                    .get(&(cell(bx), cell(bz)))
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|&b| b != i && nodes[b].contains_xz(bx, bz))
                    .map(|b| (nodes[b].height_at(bx, bz), b))
                    .filter(|(y, _)| *y < up + HE_CLIMBS && *y > up - DROPS)
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((_, b)) = below
                    && nodes[i].links.iter().all(|l| l.target as usize != b)
                    && drops[i].iter().all(|(to, _)| *to != b)
                {
                    drops[i].push((b, Vec3::new(x, up, z)));
                }
            }
        }
        Self { spots, drops }
    }
}

impl Land {
    /// The part he is in when he stands in `node`.
    fn on_from(&self, part: usize) -> &BTreeSet<usize> {
        &self.parts[part].on
    }

    /// Sort the reached nodes into parts by the ways `to` leads.
    fn sort(&mut self, to: &[Vec<usize>], area: impl Fn(usize) -> f32) {
        // Tarjan's, without recursion: a part is found after all it leads on to.
        let n = to.len();
        let (mut index, mut low) = (vec![usize::MAX; n], vec![0; n]);
        let (mut on_stack, mut stack, mut next) = (vec![false; n], Vec::new(), 0);
        for start in 0..n {
            if self.way[start].is_none() || index[start] != usize::MAX {
                continue;
            }
            let mut work = vec![(start, 0)];
            while let Some(&(at, k)) = work.last() {
                if k == 0 {
                    (index[at], low[at]) = (next, next);
                    next += 1;
                    stack.push(at);
                    on_stack[at] = true;
                }
                if let Some(&b) = to[at].get(k) {
                    work.last_mut().expect("just seen").1 += 1;
                    if index[b] == usize::MAX {
                        work.push((b, 0));
                    } else if on_stack[b] {
                        low[at] = low[at].min(index[b]);
                    }
                    continue;
                }
                work.pop();
                if let Some(&(before, _)) = work.last() {
                    low[before] = low[before].min(low[at]);
                }
                if low[at] == index[at] {
                    let id = self.parts.len();
                    let mut part = Part {
                        nodes: Vec::new(),
                        area: 0.0,
                        on: BTreeSet::from([id]),
                    };
                    while let Some(node) = stack.pop() {
                        on_stack[node] = false;
                        self.part[node] = Some(id);
                        part.area += area(node);
                        part.nodes.push(node);
                        if node == at {
                            break;
                        }
                    }
                    for &node in &part.nodes {
                        for &b in &to[node] {
                            if let Some(other) = self.part[b].filter(|&p| p != id) {
                                part.on.extend(self.parts[other].on.iter().copied());
                            }
                        }
                    }
                    self.parts.push(part);
                }
            }
        }
    }
}

impl Runner<'_> {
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

    /// What of the moving world stops him at `collider`; `None` if it lets him by or he can get it
    /// out of his way.
    fn stops(&self, collider: Option<ColliderId>) -> Option<String> {
        let g = self.g();
        let Some(collider) = collider else {
            return Some("a barrier field".into());
        };
        if let Some((id, door)) = g.doors().find(|(id, _)| id.to_u64() == collider.0) {
            let shut = matches!(door.state, DoorState::Closed | DoorState::Closing);
            return (shut && (door.locked || g.locked_door(collider)))
                .then(|| format!("door {}", self.name(id)));
        }
        let broken = g
            .static_breakables()
            .any(|b| b.entity.to_u64() == collider.0 && b.damageable());
        if broken {
            return None;
        }
        let id = EntityId::from_u64(collider.0);
        let class = g
            .model()
            .world()
            .class_of(id)
            .ok()
            .and_then(|c| g.model().world().registry().class_name(c));
        let who = match class {
            Some(class) => format!("{class} {}", self.name(id)),
            None => "something that moves".to_owned(),
        };
        Some(who)
    }

    /// Where he can get to from where he stands.
    fn land(&self) -> Land {
        let nodes = &self.nav.mesh().nodes;
        let mut land = Land {
            way: vec![None; nodes.len()],
            part: vec![None; nodes.len()],
            parts: Vec::new(),
            shut: BTreeMap::new(),
        };
        let feet = self.d.session().feet();
        let far = |&i: &usize| nodes[i].center().distance(feet);
        let nearest = || (0..nodes.len()).min_by(|a, b| far(a).total_cmp(&far(b)));
        let Some(start) = self.nav.node_at(feet).or_else(nearest) else {
            return land;
        };
        let fields = self.g().barrier_set();
        let world = fields.around(self.d.session().collision_world(), BarrierMover::Player);
        let moving = QueryFilter {
            statics: false,
            ..level_filter()
        };
        // What stops him on a straight way over a floor.
        let leg = |from: Vec3, to: Vec3, filter: &QueryFilter| -> Option<(String, Vec3)> {
            for up in [0.7, 1.4] {
                let (mut at, to) = (from + Vec3::Y * up, to + Vec3::Y * up);
                // Past what gives way.
                for _ in 0..6 {
                    let line = to - at;
                    let hit = Ray::new(at, line)
                        .and_then(|ray| world.raycast(&ray, line.length(), filter));
                    let Some(hit) = hit else {
                        break;
                    };
                    if hit.collider.is_none() && filter.statics && hit.triangle.is_some() {
                        return Some((String::new(), hit.point));
                    }
                    if let Some(what) = self.stops(hit.collider) {
                        return Some((what, hit.point));
                    }
                    at = hit.point + line.normalize_or_zero() * 0.6;
                    if (to - at).dot(line) <= 0.0 {
                        break;
                    }
                }
            }
            None
        };
        let mut to: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        land.way[start] = Some(0.0);
        let mut queue = std::collections::VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            let so_far = land.way[at].expect("queued");
            let links = nodes[at]
                .links
                .iter()
                .map(|l| (l.target as usize, l.point, false));
            let drops = self.ways.drops[at].iter().map(|&(b, p)| (b, p, true));
            for (b, point, drop) in links.chain(drops) {
                let (x, z) = (point.x, point.z);
                let (up, down) = (nodes[at].height_at(x, z), nodes[b].height_at(x, z));
                if down - up >= HE_CLIMBS {
                    continue;
                }
                let (here, there) = (Vec3::new(x, up, z), Vec3::new(x, down, z));
                let mut stop = leg(nodes[at].center(), here, &moving)
                    .or_else(|| leg(there, nodes[b].center(), &moving));
                if stop.is_none() && drop {
                    // No link says that nothing of the level stands between the two.
                    let over = Vec3::Y * (up.max(down) - up);
                    let out = (nodes[b].center() - here) * Vec3::new(1.0, 0.0, 1.0);
                    let out = out.normalize_or_zero();
                    stop = leg(
                        here + over - out * 0.6,
                        here + over + out * 0.9,
                        &level_filter(),
                    );
                }
                if let Some((what, point)) = stop {
                    if !what.is_empty() {
                        land.shut.entry(what).or_insert(point);
                    }
                    continue;
                }
                to[at].push(b);
                if land.way[b].is_none() {
                    let long = nodes[at].center().distance(nodes[b].center());
                    land.way[b] = Some(so_far + long);
                    queue.push_back(b);
                }
            }
        }
        land.sort(&to, |i| {
            f32::from(nodes[i].width) * f32::from(nodes[i].depth)
        });
        land
    }

    /// The parts of `land` from which a shot meets `p`, and the way to the nearest such place.
    fn shots(&self, land: &Land, p: &PuppetRuntime) -> (BTreeSet<usize>, f32) {
        let world = self.d.session().collision_world();
        let slack = p.hull.radius.max(0.5);
        let aims = [
            p.shoot_target(),
            p.position + Vec3::Y * (p.hull.top - 0.2).max(0.2),
        ];
        let (mut parts, mut nearest) = (BTreeSet::new(), f32::MAX);
        for (i, spots) in self.ways.spots.iter().enumerate() {
            let (Some(way), Some(part)) = (land.way[i], land.part[i]) else {
                continue;
            };
            if parts.contains(&part) && way >= nearest {
                continue;
            }
            let hit = spots.iter().any(|spot| {
                let eye = *spot + Vec3::Y * EYES;
                aims.iter()
                    .any(|&aim| eye.distance(aim) < SHOOTS && sees(world, eye, aim, slack))
            });
            if hit {
                parts.insert(part);
                nearest = nearest.min(way);
            }
        }
        (parts, nearest)
    }

    /// The parts he may be in and from which he can never shoot who is shot from `shots`.
    fn cut_off(&self, land: &Land, shots: &BTreeSet<usize>) -> Vec<usize> {
        (0..land.parts.len())
            .filter(|&p| land.parts[p].area >= PART && land.on_from(p).is_disjoint(shots))
            .collect()
    }

    /// The enemies alive that a script waits for the death of.
    fn awaited(&self) -> Vec<EntityId> {
        let g = self.g();
        let mut spawners = BTreeSet::new();
        let mut own = BTreeSet::new();
        for (id, event) in g.macros().awaited_events() {
            if event.ends_with("Killed") {
                spawners.insert(id);
            }
            if event.ends_with("Killed") || event.ends_with("Died") {
                own.insert(id);
            }
        }
        g.alive_puppets()
            .filter(|p| p.present() && p.alignment == Alignment::Evil && !p.passive)
            .filter(|p| own.contains(&p.entity) || spawners.contains(&g.spawner_of(p.entity)))
            .map(|p| p.entity)
            .collect()
    }

    /// Look at who is there: who is new, who is one too many, which friend fell.
    fn look(&mut self) {
        let chapter = self.chapter();
        self.chapters.insert(chapter);
        let now = self.d.time();
        for id in self.awaited() {
            if self.seen.contains_key(&id) {
                continue;
            }
            let source = Some(self.g().spawner_of(id)).filter(|&s| s != EntityId::NULL);
            let source = source.unwrap_or(id);
            let count = self.of.entry(source).or_default();
            *count += 1;
            let extra = *count > OF_ONE;
            self.seen.insert(
                id,
                Followed {
                    since: now,
                    source,
                    judged: extra,
                    thrown: self.asks.throw <= 0.0,
                },
            );
            if extra {
                kill(&mut self.d, id);
            }
        }
        let ready: Vec<EntityId> = self
            .seen
            .iter()
            .filter(|(_, f)| !f.thrown && !f.judged && now - f.since > 1.5)
            .map(|(&id, _)| id)
            .collect();
        for id in ready {
            self.throw(id);
        }
        let mut fell = Vec::new();
        let riders = self.riders();
        let g = self.d.session().gameplay();
        for p in g.alive_puppets().filter(|p| p.present()) {
            if p.alignment == Alignment::Evil || riders.contains(&p.entity) || !p.walks_on_ground()
            {
                self.friends.remove(&p.entity);
                continue;
            }
            let was = self.friends.entry(p.entity).or_default();
            was.push(p.position.y);
            if was.len() > 10 {
                was.remove(0);
            }
            if was[0] - p.position.y > 2.5 {
                fell.push((p.entity, was[0], p.position));
                was.clear();
            }
        }
        for (id, from, at) in fell {
            eprintln!(
                "BEHIND FRIEND FALLS {}/{} {} from {from:.1} to {at:.1}",
                self.level,
                self.chapter(),
                self.name(id)
            );
        }
    }

    /// Who sits on another.
    fn riders(&self) -> BTreeSet<EntityId> {
        let g = self.g();
        g.alive_puppets()
            .flat_map(|p| g.riders_of(p.entity))
            .collect()
    }

    /// Put `id` where a throw would take it: up and away, as far as nothing is in the way.
    fn throw(&mut self, id: EntityId) {
        self.seen.get_mut(&id).expect("followed").thrown = true;
        let world = self.d.session().collision_world();
        let Some(p) = self.g().puppet(id).filter(|p| p.walks_on_ground()) else {
            return;
        };
        if self.riders().contains(&id) || !self.g().riders_of(id).is_empty() {
            return;
        }
        let mut at = p.position + Vec3::Y * (0.5 * p.hull.top).max(1.0);
        let room = p.hull.radius + 0.5;
        let angle = (id.index() * 37 % 64) as f32 * std::f32::consts::TAU / 64.0;
        let long = self.asks.throw * (0.4 + (id.index() * 13 % 7) as f32 / 10.0);
        let way = Vec3::new(angle.cos(), 0.0, angle.sin()) * long * 0.5;
        for leg in [way + Vec3::Y * long * 0.5, way - Vec3::Y * long * 0.2] {
            let length = leg.length() + room;
            let free = Ray::new(at, leg)
                .and_then(|ray| world.raycast(&ray, length, &level_filter()))
                .map_or(length, |hit| hit.distance);
            at += leg.normalize_or_zero() * (free - room).max(0.0);
        }
        let to = at;
        if let Some(p) = self.d.playing_mut().session.gameplay_mut().puppet_mut(id) {
            p.position = to;
        }
    }

    /// `seconds` of play; `false` once the level is over.
    fn play(&mut self, seconds: f32) -> bool {
        let end = self.d.time() + seconds;
        while self.d.time() < end {
            if !self.d.frame() || !self.d.on_level() {
                return false;
            }
            if self.d.frames.is_multiple_of(6) {
                self.look();
            }
        }
        true
    }

    /// Where he goes for what `(id, event)` asks of him, if he can get there; else why not.
    fn place(&self, land: &Land, id: EntityId, event: &str) -> Result<Vec3, String> {
        let g = self.g();
        let world = self.d.session().collision_world();
        let spots = || {
            let on = |(i, _): &(usize, &Vec<Vec3>)| land.way[*i].is_some();
            let all = self.ways.spots.iter().enumerate().filter(on);
            all.flat_map(|(_, s)| s.iter().copied())
        };
        let nearest = |at: Vec3, fits: &dyn Fn(Vec3) -> bool| {
            spots()
                .filter(|&s| fits(s))
                .min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)))
        };
        let round = |at: Vec3, reach: f32| {
            let near = |s: Vec3| {
                super::city::flat(s, at) < reach + SPOTS && (s.y - at.y).abs() < reach + 1.5
            };
            nearest(at, &near)
        };
        if let Some((_, area)) = g.trigger_areas().find(|(a, _)| *a == id) {
            let touches = |feet: Vec3| {
                area.touches(&ss2_game::triggers::Toucher::player(
                    ss2_game::entities::player_entity_id(0),
                    &ss2_game::player_hull::PlayerHull::standing(feet),
                ))
            };
            if let Some(spot) = nearest(area.position, &touches) {
                return Ok(spot);
            }
            // Smaller than the places are apart: a place at it, on a floor he gets to.
            let at = area.position;
            for i in -3..=3 {
                for k in -3..=3 {
                    let side = area.radius.max(1.0) / 3.0;
                    let (x, z) = (at.x + i as f32 * side, at.z + k as f32 * side);
                    let floor = self.nav.node_at(Vec3::new(x, at.y, z));
                    let Some(node) = floor.filter(|&n| land.way[n].is_some()) else {
                        continue;
                    };
                    let feet = Vec3::new(x, self.nav.mesh().nodes[node].height_at(x, z), z);
                    if touches(feet) {
                        return Ok(feet);
                    }
                }
            }
            return Err(format!("area at {at:.0}"));
        }
        let at = g.entity_position(id);
        match event {
            "Picked" | "OnePicked" | "GroupPicked" | "AllPicked" => {
                let net = g.replica_capture();
                let items: Vec<Vec3> = net
                    .items
                    .iter()
                    .filter(|i| i.id == id || i.spawner == id)
                    .map(|i| i.position)
                    .collect();
                if items.is_empty() {
                    return Err("no item".into());
                }
                let at = items.iter().find(|&&i| round(i, 1.5).is_some());
                at.copied().ok_or(format!("items at {:.0}", items[0]))
            }
            "Destroyed" | "Broken" | "Damaged" => {
                let at = at.ok_or("no place")?;
                let aim = at + Vec3::Y;
                let sees =
                    |s: Vec3| s.distance(at) < SHOOTS && sees(world, s + Vec3::Y * EYES, aim, 2.5);
                nearest(at, &sees).ok_or(format!("nobody can hit it at {at:.0}"))
            }
            _ => {
                let at = at.ok_or("no place")?;
                round(at, 3.0).ok_or(format!("at {at:.0}"))
            }
        }
    }

    /// What scripts wait for that he brings about and has not tried.
    fn goals(&self) -> Vec<(EntityId, String)> {
        let g = self.g();
        let of_him = |event: &str| {
            matches!(
                event,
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
            )
        };
        g.macros()
            .awaited_events()
            .into_iter()
            .filter(|a| of_him(&a.1) && !self.tried.contains(a))
            .filter(|(id, event)| g.puppet(*id).is_none() || event != "Damaged")
            .filter(|(id, _)| {
                let area = g.trigger_areas().find(|(a, _)| a == id);
                area.is_none_or(|(_, area)| !area.activated)
            })
            .collect()
    }

    /// Do the next thing the scripts wait for, the nearest first; with `anyhow` also one he cannot
    /// get to. `false` if there is none.
    fn go_on(&mut self, anyhow: bool) -> bool {
        let land = self.land();
        let feet = self.d.session().feet();
        let mut best: Option<(f32, EntityId, String, Result<Vec3, String>)> = None;
        for (id, event) in self.goals() {
            let place = self.place(&land, id, &event);
            if place.is_err() != anyhow {
                continue;
            }
            let to = place.clone().ok();
            let far = to
                .or_else(|| self.g().entity_position(id))
                .map_or(f32::MAX, |at| at.distance(feet));
            if best.as_ref().is_none_or(|(b, ..)| far < *b) {
                best = Some((far, id, event, place));
            }
        }
        let Some((far, id, event, place)) = best else {
            return false;
        };
        if anyhow || self.asks.all {
            let shut: Vec<String> = land
                .shut
                .iter()
                .map(|(what, at)| format!("{what} at {at:.0}"))
                .collect();
            eprintln!(
                "BEHIND {} t={:.0} {}/{} {event}@{} {far:.0} m off, player {feet:.0}: {:?}{}",
                if anyhow { "NO WAY TO" } else { "goal" },
                self.d.time(),
                self.level,
                self.chapter(),
                self.name(id),
                place,
                if anyhow {
                    format!(" shut {shut:?}")
                } else {
                    String::new()
                }
            );
        }
        self.tried.insert((id, event.clone()));
        let seen = format!("{event}@{}", self.g().entity_name(id).unwrap_or("?"));
        let told = self.d.events.len();
        let to = place.ok().or_else(|| self.g().entity_position(id));
        if let Some(to) = to {
            self.d.teleport(to + Vec3::Y * 0.05);
        }
        if !self.play(0.5) {
            return true;
        }
        if !self.d.events[told..].iter().any(|(_, e)| *e == seen) {
            // A thing done with the keys: say it was done.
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
        self.play(1.0);
        true
    }

    /// As far from here as he gets.
    fn go_far(&mut self) {
        let land = self.land();
        let far = |i: &usize| land.way[*i].filter(|w| *w < 400.0);
        let last = (0..land.way.len())
            .filter(|i| far(i).is_some())
            .max_by(|a, b| far(a).partial_cmp(&far(b)).expect("finite"));
        if let Some(node) = last {
            let to = self.nav.mesh().nodes[node].center();
            self.d.teleport(to + Vec3::Y * 0.05);
        }
    }

    fn tell(&mut self, verdict: &str, id: EntityId, more: &str) {
        *self.sums.entry(verdict.to_owned()).or_default() += 1;
        let Some(p) = self.g().puppet(id) else {
            return;
        };
        let kind = file_name(p.params_path.as_deref());
        eprintln!(
            "BEHIND {verdict} {}/{} {kind}#{} from {} at {:.1}, player {:.1}: {more}\n    {}\n    {}",
            self.level,
            self.chapter(),
            id.index(),
            self.name(self.seen[&id].source),
            p.position,
            self.d.session().feet(),
            rights(p),
            doing(p),
        );
    }

    /// Judge the living that a script waits for; `false` if there are none.
    fn judge(&mut self) -> bool {
        let there = |r: &Self| -> Vec<EntityId> {
            let on = |id: &EntityId| r.seen.get(id).is_some_and(|f| !f.judged);
            r.awaited().into_iter().filter(on).collect()
        };
        if there(self).is_empty() {
            return false;
        }
        self.go_far();
        if !self.play(SETTLES) {
            return true;
        }
        let land = self.land();
        let mut lost: Vec<(EntityId, Vec<usize>)> = Vec::new();
        for id in there(self) {
            let p = self.g().puppet(id).expect("alive");
            let (shots, _) = self.shots(&land, p);
            let cut = self.cut_off(&land, &shots);
            if cut.is_empty() {
                *self.sums.entry("reached".into()).or_default() += 1;
                self.seen.get_mut(&id).expect("followed").judged = true;
                kill(&mut self.d, id);
            } else {
                lost.push((id, cut));
            }
        }
        // Into the part most of them are out of reach from.
        let mut votes: BTreeMap<usize, usize> = BTreeMap::new();
        for part in lost.iter().flat_map(|(_, cut)| cut) {
            *votes.entry(*part).or_default() += 1;
        }
        let worst = votes
            .iter()
            .max_by(|a, b| {
                let area = |p: &usize| land.parts[*p].area;
                a.1.cmp(b.1).then(area(a.0).total_cmp(&area(b.0)))
            })
            .map(|(&p, _)| p);
        let Some(part) = worst else {
            return true;
        };
        let nodes = &self.nav.mesh().nodes;
        let inside = &land.parts[part].nodes;
        let middle = inside.iter().map(|&n| nodes[n].center()).sum::<Vec3>() / inside.len() as f32;
        let to = inside
            .iter()
            .map(|&n| nodes[n].center())
            .min_by(|a, b| a.distance(middle).total_cmp(&b.distance(middle)))
            .expect("a part has nodes");
        let shut: Vec<&String> = land.shut.keys().collect();
        eprintln!(
            "BEHIND part of {:.0} m2 at {to:.0} of {} parts, {:.0} m2 in all, shut {shut:?}",
            land.parts[part].area,
            land.parts.len(),
            land.parts.iter().map(|p| p.area).sum::<f32>()
        );
        self.d.teleport(to + Vec3::Y * 0.05);
        let from = self.d.time();
        lost.retain(|(_, cut)| cut.contains(&part));
        while !lost.is_empty() && self.d.time() - from < self.asks.seconds {
            if !self.play(2.0) {
                return true;
            }
            let land = self.land();
            // From wherever he can still get to.
            for (id, _) in std::mem::take(&mut lost) {
                let gone = format!("after {:.0} s", self.d.time() - from);
                let Some(p) = self.g().puppet(id).filter(|p| p.alive) else {
                    *self.sums.entry("died by itself".into()).or_default() += 1;
                    eprintln!("BEHIND died by itself #{} {gone}", id.index());
                    continue;
                };
                let (shots, _) = self.shots(&land, p);
                if shots.is_empty() {
                    lost.push((id, Vec::new()));
                } else {
                    self.tell("came", id, &gone);
                    self.seen.get_mut(&id).expect("followed").judged = true;
                    kill(&mut self.d, id);
                }
            }
        }
        for (id, _) in lost {
            self.tell("HELD", id, "holds the level");
            self.seen.get_mut(&id).expect("followed").judged = true;
            kill(&mut self.d, id);
        }
        true
    }

    /// The spawners whose dead some script waits for and whose lost enemies the original does not
    /// give up: only those of the evil count limit are.
    fn never_given_up(&self) {
        let g = self.g();
        let named: BTreeSet<EntityId> = g
            .macros()
            .events_named()
            .into_iter()
            .filter(|(_, _, event)| event.ends_with("Killed"))
            .map(|(_, id, _)| id)
            .collect();
        for s in g.spawner_infos() {
            if named.contains(&s.entity) && s.limit_type != 3 && s.template_params.is_some() {
                eprintln!(
                    "BEHIND NEVER GIVEN UP {} {} limit {} {} total {}",
                    self.level,
                    self.name(s.entity),
                    s.limit_type,
                    file_name(s.template_params.as_deref()),
                    s.total
                );
            }
        }
    }

    fn run(&mut self) {
        if !self.play(3.0) {
            return;
        }
        while self.d.on_level() && self.d.time() < self.asks.most {
            if self.g().current_camera().is_some() {
                self.play(1.0);
            } else if self.go_on(false) {
                // As far as he gets, before he looks back.
            } else if self.judge() {
                self.play(2.0);
            } else {
                // A script may only be counting seconds, or a wave be on its way.
                let events = self.d.events.len();
                self.play(8.0);
                if !self.d.on_level() {
                    return;
                }
                let news = self.d.events.len() > events && !self.awaited().is_empty();
                if !news && self.goals().is_empty() {
                    self.play(20.0);
                    if self.goals().is_empty() && self.awaited().is_empty() {
                        return;
                    }
                } else if !news && !self.go_on(false) {
                    self.go_on(true);
                }
            }
        }
    }
}

/// `SS2_BEHIND_LEVEL` names levels (commas) or `all`; `SS2_BEHIND_PART=i/n` takes every n-th.
#[test]
fn nothing_awaited_is_left_behind() {
    let (Ok(dir), Ok(asked)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_BEHIND_LEVEL"),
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
        seconds: number("SS2_BEHIND_SECONDS", 140.0),
        most: number("SS2_BEHIND_MOST", 1800.0),
        all: std::env::var_os("SS2_BEHIND_ALL").is_some(),
        throw: number("SS2_BEHIND_THROW", 0.0),
    };
    let only = std::env::var("SS2_BEHIND_CHAPTER").ok();
    for level in super::sweep::asked_levels(&dir, &asked, "SS2_BEHIND_PART") {
        let began = Instant::now();
        let nav = super::city::navigation(&level);
        let ways = Ways::of(&nav);
        let mut done: BTreeSet<String> = BTreeSet::new();
        let mut starts: Vec<Option<String>> = vec![only.clone()];
        let mut sums: BTreeMap<String, usize> = BTreeMap::new();
        let mut played = 0.0;
        while let Some(chapter) = starts.pop() {
            if chapter.as_ref().is_some_and(|c| done.contains(c)) {
                continue;
            }
            eprintln!("BEHIND ==== {level} from {chapter:?}");
            let mut d = Driver::start_at(&level, chapter.as_deref()).expect("game data");
            d.refill_to_the_most();
            let g = d.session().gameplay();
            let chain: Vec<String> = g
                .chapter_chain()
                .into_iter()
                .filter_map(|id| g.entity_name(id).map(str::to_owned))
                .collect();
            let mut runner = Runner {
                d,
                level: level.clone(),
                nav: &nav,
                ways: &ways,
                asks: &asks,
                seen: BTreeMap::new(),
                of: BTreeMap::new(),
                tried: BTreeSet::new(),
                chapters: BTreeSet::new(),
                friends: BTreeMap::new(),
                sums: std::mem::take(&mut sums),
            };
            if chapter.is_none() {
                runner.never_given_up();
            }
            runner.run();
            played += runner.d.time();
            eprintln!(
                "BEHIND ran {:.0} s, chapters {:?}, on the level {}",
                runner.d.time(),
                runner.chapters,
                runner.d.on_level()
            );
            done.extend(chapter);
            done.append(&mut runner.chapters);
            sums = runner.sums;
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
            "BEHIND DONE {level}: {sums:?}, played {played:.0} s in {:.0} s",
            began.elapsed().as_secs_f32()
        );
    }
}
