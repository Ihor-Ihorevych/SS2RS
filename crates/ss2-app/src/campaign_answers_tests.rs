//! What a player does in a level is answered (roadmap T09-867). Each level is loaded by the app at
//! each of its chapters; for every event its scripts wait for that a player brings about (a
//! detector walked into, a thing used, taken, carried, shot, picked up or boarded) a player is put
//! a few steps from the thing and does it with the keys, and the tool says whether the event came,
//! how, and what the scripts did then. What that makes the scripts wait for next is tried from
//! there. Then every detector, item, jump pad and ride of the level that was not tried is, by itself. It
//! judges nothing: somebody reads it beside the level's scripts. How to start it: `docs/SCENARIOS.md`.
//! Needs the game data; what it prints is game content and stays out of the repository.

use super::*;
use ss2_game::coop::{CoopHost, NetInput, PlayerSlot, held, pressed};
use ss2_game::entities::GameplayWorld;
use ss2_game::player_hull::{PLAYER_HULL_HEIGHT, PLAYER_HULL_RADIUS, PlayerHull};
use ss2_game::triggers::{AreaShape, Toucher, TriggerArea};
use ss2_physics::query::{QueryWorld, Shape};
use ss2_sim::World;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// An event a script waits for: the object and its name.
type Asked = (EntityId, String);

/// How a player brings an event about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    WalkIn,
    Carry,
    Use,
    Take,
    Shoot,
    Pick,
    Board,
    SkipCamera,
}

/// What can be asked of the tool from outside.
struct Asks {
    /// Seconds of play for each chapter.
    seconds: f32,
    /// Seconds watched after each answer.
    watch: f32,
    /// Only objects whose name holds this.
    only: Option<String>,
    /// How often a chapter's enemies are killed to see what comes after them.
    kills: u32,
}

pub(super) fn level_filter() -> QueryFilter {
    QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    }
}

fn hull() -> Shape {
    Shape::Capsule {
        half_height: PLAYER_HULL_HEIGHT * 0.5 - PLAYER_HULL_RADIUS,
        radius: PLAYER_HULL_RADIUS,
    }
}

/// Where a player let down from feet height `from` at `x`, `z` comes to stand, at most `down`
/// lower; `None` if he does not fit there or finds no floor.
pub(super) fn stand_at(world: &QueryWorld, x: f32, z: f32, from: f32, down: f32) -> Option<Vec3> {
    let middle = PLAYER_HULL_HEIGHT * 0.5;
    let start = Vec3::new(x, from + middle, z);
    let hit = world
        .shapecast(&hull(), start, Vec3::NEG_Y * down, &level_filter())
        .ok()??;
    let stands = !hit.started_overlapping && hit.normal.y > 0.7;
    stands.then(|| Vec3::new(x, from - hit.distance + 0.03, z))
}

/// Whether a player can go straight from `a` to `b`, stepping over what is up to half a metre.
fn way_is_free(world: &QueryWorld, a: Vec3, b: Vec3) -> bool {
    let lift = Vec3::Y * (PLAYER_HULL_HEIGHT * 0.5 + 0.5);
    matches!(
        world.shapecast(&hull(), a + lift, b - a, &level_filter()),
        Ok(None)
    )
}

fn sees(world: &QueryWorld, from: Vec3, to: Vec3, slack: f32) -> bool {
    let line = to - from;
    Ray::new(from, line)
        .and_then(|ray| world.raycast(&ray, line.length(), &level_filter()))
        .is_none_or(|hit| hit.distance > line.length() - slack)
}

fn touches(area: &TriggerArea, feet: Vec3) -> bool {
    area.touches(&Toucher::player(
        ss2_game::entities::player_entity_id(0),
        &PlayerHull::standing(feet),
    ))
}

/// Half the size of the box round an area.
fn half_size(area: &TriggerArea) -> Vec3 {
    let turned = |rotation: ss2_core::math::Quat, half: Vec3| {
        (rotation * Vec3::X).abs() * half.x
            + (rotation * Vec3::Y).abs() * half.y
            + (rotation * Vec3::Z).abs() * half.z
    };
    match area.shape {
        AreaShape::Sphere => Vec3::splat(area.radius),
        AreaShape::Box {
            half_extents,
            rotation,
        } => turned(rotation, half_extents),
        AreaShape::Cylinder {
            radius,
            half_height,
            capsule,
            rotation,
        } => {
            let cap = if capsule { radius } else { 0.0 };
            turned(rotation, Vec3::new(radius, half_height + cap, radius))
        }
    }
}

/// Places where a standing player touches `area`, the nearest to its middle first.
fn places_in(world: &QueryWorld, area: &TriggerArea) -> Vec<Vec3> {
    let half = half_size(area);
    let mut out: Vec<Vec3> = Vec::new();
    let steps = 4;
    for i in -steps..=steps {
        for k in -steps..=steps {
            let part = Vec3::new(i as f32, 0.0, k as f32) / steps as f32;
            let at = area.position + part * (half + Vec3::splat(PLAYER_HULL_RADIUS));
            for from in [half.y + 0.3, 0.0, -half.y + 0.3] {
                let from = area.position.y + from;
                let down = from - (area.position.y - half.y) + PLAYER_HULL_HEIGHT;
                if let Some(feet) = stand_at(world, at.x, at.z, from, down)
                    && touches(area, feet)
                    && out.iter().all(|o| o.distance(feet) > 0.2)
                {
                    out.push(feet);
                }
            }
        }
    }
    let far = |p: &Vec3| city::flat(*p, area.position);
    out.sort_by(|a, b| far(a).total_cmp(&far(b)));
    out
}

/// Places outside `area` from which a player walks straight to `spot` inside it, nearest first.
fn ways_in(world: &QueryWorld, area: &TriggerArea, spot: Vec3) -> Vec<Vec3> {
    let mut out = Vec::new();
    for k in 0..16 {
        if out.len() == 3 {
            break;
        }
        // Sixteen ways, one after another far apart.
        let angle = (k * 5 % 16) as f32 * std::f32::consts::TAU / 16.0;
        let step = Vec3::new(angle.cos(), 0.0, angle.sin()) * 0.5;
        let mut at = spot;
        for _ in 0..100 {
            let next = at + step;
            let Some(next) = stand_at(world, next.x, next.z, at.y + 0.55, 1.2) else {
                break;
            };
            if !way_is_free(world, at, next) {
                break;
            }
            at = next;
            if !touches(area, at) && area.distance_to(at + Vec3::Y) > PLAYER_HULL_RADIUS + 0.6 {
                out.push(at);
                break;
            }
        }
    }
    out.sort_by(|a, b| a.distance(spot).total_cmp(&b.distance(spot)));
    out
}

/// Places a player can stand at about `far` metres from `at`, at a height from which he reaches it.
pub(super) fn places_round(world: &QueryWorld, at: Vec3, far: &[f32]) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::new();
    for &r in far {
        for k in 0..12 {
            let angle = k as f32 * std::f32::consts::TAU / 12.0;
            let (x, z) = (at.x + r * angle.cos(), at.z + r * angle.sin());
            for from in [2.5, 0.6, -1.0] {
                if let Some(feet) = stand_at(world, x, z, at.y + from, from + 4.0)
                    && out.iter().all(|o| o.distance(feet) > 0.3)
                {
                    out.push(feet);
                }
            }
        }
    }
    out
}

/// Up to four places with a free view of `aim`, the middle of something `size` from there to its
/// corners, where he can stand or, if there is none, in the air (`false`).
fn places_to_shoot(world: &QueryWorld, aim: Vec3, size: f32) -> Vec<(Vec3, bool)> {
    let eye = Vec3::Y * 1.7;
    let mut out: Vec<(Vec3, bool)> = Vec::new();
    for stands in [true, false] {
        for r in [15.0_f32, 9.0, 21.0, 5.0, 30.0, 45.0] {
            for k in 0..12 {
                // Far apart one after another.
                let angle = (k * 5 % 12) as f32 * std::f32::consts::TAU / 12.0;
                let (x, z) = (aim.x + r * angle.cos(), aim.z + r * angle.sin());
                let feet = if stands {
                    stand_at(world, x, z, aim.y + 6.0, 50.0)
                } else {
                    Some(Vec3::new(x, aim.y, z))
                };
                if let Some(feet) = feet
                    && out.len() < 4
                    && sees(world, feet + eye, aim, size.max(1.5))
                {
                    out.push((feet, stands));
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

/// What of `id` to look at: where it is solid, its middle, and up along it.
fn aims_of(g: &GameplayWorld, id: EntityId) -> Vec<Vec3> {
    let mut out = Vec::new();
    // What of it is solid now, where an animation has it.
    let solid = g.colliders().into_iter().filter(|c| c.id.0 == id.to_u64());
    let solid: Vec<Vec3> = solid.map(|c| c.position).collect();
    out.extend(solid.iter().step_by(solid.len() / 4 + 1));
    if let Some(bounds) = g.static_breakable(id).map(|b| b.bounds()) {
        out.push((bounds.min + bounds.max) * 0.5);
    }
    if let Some(at) = g.entity_position(id) {
        out.extend([0.0, 0.5, 1.0, 1.5, 2.0, -0.5].map(|up| at + Vec3::Y * up));
    }
    out
}

/// What the view from `feet` meets on the way to each part of `id` it can be aimed at.
fn views_of(g: &GameplayWorld, world: &QueryWorld, feet: Vec3, id: EntityId) -> BTreeSet<String> {
    let eye = feet + Vec3::Y * 1.6;
    let look = |aim: Vec3| {
        let all = ss2_physics::ballistics::ignore_collider(None);
        let way = (aim - eye).normalize_or_zero();
        let hit = ss2_physics::ballistics::ray_hit(world, eye, way, 80.0, &all);
        hit.map_or("nothing".to_string(), |h| {
            let by = h.collider.map(|c| EntityId::from_u64(c.0));
            let by = by.map(|id| (g.entity_name(id), id.index()));
            format!("{by:?} at {:.1} of {:.1} m", h.distance, aim.distance(eye))
        })
    };
    aims_of(g, id).into_iter().map(look).collect()
}

fn aim_of(g: &GameplayWorld, id: EntityId, turn: usize) -> Option<Vec3> {
    let aims = aims_of(g, id);
    aims.get(turn % aims.len().max(1)).copied()
}

/// A level at a chapter, and what was found out in it.
struct Try<'a> {
    d: Driver,
    level: String,
    chapter: Option<String>,
    asks: &'a Asks,
    /// The level was left: the driver has to be started anew.
    left: bool,
    /// Every event there was, whoever brought it about.
    seen: BTreeSet<Asked>,
    /// What is being tried, and where he stood as it came.
    asking: Asked,
    stood: Option<(Vec3, Vec3)>,
    pressed_at: Option<Stand>,
}

/// A state of play to try things from.
struct Node {
    state: Vec<u8>,
    path: String,
}

impl Try<'_> {
    fn world(&self) -> &QueryWorld {
        self.d.session().collision_world()
    }

    fn gameplay(&self) -> &GameplayWorld {
        self.d.session().gameplay()
    }

    /// `id` as a reader finds it in the level.
    fn what(&self, id: EntityId) -> String {
        let g = self.gameplay();
        let class = g
            .model()
            .world()
            .class_of(id)
            .ok()
            .and_then(|c| g.model().world().registry().class_name(c))
            .unwrap_or("gone");
        let at = g
            .entity_position(id)
            .map_or_else(String::new, |p| format!(" at {p:.1}"));
        let name = g.entity_name(id).unwrap_or("?");
        format!("{name}#{} ({class}{at})", id.index())
    }

    fn state(&self) -> Vec<u8> {
        self.d.session().save_state().expect("a state")
    }

    /// Note the events there were, and forget them.
    fn note(&mut self) {
        let named = self.d.events.iter().zip(&self.d.objects);
        self.seen.extend(named.filter_map(|((_, e), o)| {
            let (name, _) = e.split_once('@')?;
            Some(((*o)?, name.to_owned()))
        }));
        self.d.events.clear();
        self.d.objects.clear();
    }

    fn put(&mut self, state: &[u8]) {
        self.note();
        if self.left || self.d.playing().is_none() || self.d.a.level_end.is_some() {
            self.left = false;
            self.d = Driver::start_at(&self.level, self.chapter.as_deref()).expect("game data");
            self.d.refill_to_the_most();
        }
        self.d.set_firing(false);
        self.d.set_walking(false);
        let session = &mut self.d.playing_mut().session;
        session.load_state(state).expect("the state of this level");
        session.gameplay_mut().set_event_log(true);
        session.gameplay_mut().set_door_collision(true);
        session.set_respawn_on_fire(false);
    }

    /// One frame; `false` once the level is left.
    fn frame(&mut self) -> bool {
        if self.d.a.level_end.is_some() || self.d.playing().is_none() {
            self.left = true;
            return false;
        }
        let before = self.d.session().feet();
        let told = self.d.events.len();
        let goes_on = self.d.frame() && self.d.a.level_end.is_none();
        let asked = &self.asking;
        if self.stood.is_none()
            && (told..self.d.events.len()).any(|i| {
                self.d.objects[i] == Some(asked.0)
                    && self.d.events[i].1.split('@').next() == Some(&asked.1)
            })
        {
            // Where he was as it came, not where that put him.
            let after = self.d.playing().map(|p| p.session.feet());
            // A step further, he touched it only then.
            let near = after.filter(|a| a.distance(before) < 1.0);
            self.stood = Some((before, near.unwrap_or(before)));
        }
        goes_on
    }

    fn wait(&mut self, seconds: f32) {
        let end = self.d.time() + seconds;
        while self.d.time() < end && self.frame() {}
    }

    fn came(&self, (id, event): &Asked) -> usize {
        self.d
            .events
            .iter()
            .zip(&self.d.objects)
            .filter(|((_, e), o)| {
                **o == Some(*id) && e.split_once('@').is_some_and(|(name, _)| name == event)
            })
            .count()
    }

    /// Put him at `from` and walk him to `to`, until `event` came more than `before` times.
    fn walk(&mut self, from: Option<Vec3>, to: Vec3, asked: &Asked, before: usize) -> bool {
        if let Some(from) = from {
            self.d.teleport(from);
            for _ in 0..6 {
                self.frame();
            }
            if self.came(asked) > before {
                return true;
            }
        }
        let start = self.d.time();
        let far = self
            .d
            .playing()
            .map_or(0.0, |p| p.session.feet().distance(to));
        let end = start + far / 5.0 + 1.5;
        while self.d.time() < end && self.d.on_level() && self.came(asked) <= before {
            let (feet, eye) = (self.d.session().feet(), self.d.session().camera().position);
            if city::flat(feet, to) < 0.15 {
                break;
            }
            self.d
                .playing_mut()
                .session
                .look_at(Vec3::new(to.x, eye.y, to.z));
            self.d.set_walking(true);
            self.frame();
        }
        if self.d.playing().is_some() {
            self.d.set_walking(false);
        }
        self.wait(0.1);
        self.came(asked) > before
    }

    fn press_use(&mut self) {
        let key = self.d.use_key();
        self.d.key(key, true);
        self.frame();
        self.frame();
        if self.d.playing().is_some() {
            self.d.key(key, false);
        }
        self.wait(0.3);
    }

    /// How a player brings `asked` about now; the reason if he cannot.
    fn how(&self, (id, event): &Asked) -> Result<How, Option<String>> {
        let g = self.gameplay();
        if g.model().world().class_of(*id).is_err() {
            return Err(None);
        }
        let area = g.trigger_areas().find(|(a, _)| a == id).map(|(_, a)| a);
        Ok(match (event.as_str(), area) {
            // Once for each time a script recharges it.
            ("Activated", Some(area)) if area.activated => {
                return Err(Some(
                    "it went off before, or a script switched it off".into(),
                ));
            }
            ("Activated", Some(_)) => How::WalkIn,
            ("CustomDetection", Some(area)) => {
                if area.registered.iter().any(|&r| g.is_player(r)) {
                    How::WalkIn
                } else if area.registered.iter().any(|&r| g.prop(r).is_some()) {
                    How::Carry
                } else {
                    let who: Vec<String> = area.registered.iter().map(|&r| self.what(r)).collect();
                    return Err(Some(format!("waits for {who:?}")));
                }
            }
            ("Used", _) if !g.usage_enabled(*id) => {
                return Err(Some("no script has let it be used yet".into()));
            }
            ("Used", _) => How::Use,
            ("BeenTaken" | "BeenThrown", _) => How::Take,
            ("Picked" | "OnePicked" | "GroupPicked" | "AllPicked", _) => {
                if self.items_of(*id).is_empty() {
                    return Err(Some("no item of it lies there yet".into()));
                }
                How::Pick
            }
            // Told once for each time a script asks.
            ("Damaged", _) if !g.tells_next_hit(*id) => {
                return Err(Some("no script asks to hear of a hit yet".into()));
            }
            ("Damaged", _) => How::Shoot,
            ("Destroyed", _) if g.static_breakable(*id).is_some_and(|b| !b.damageable()) => {
                return Err(Some("no hit can break it, only a script".into()));
            }
            ("Destroyed" | "Broken" | "Gong", _) if g.puppet(*id).is_none() => How::Shoot,
            ("AllRidersSittingInRide" | "NewRider" | "StartedRiding", _) => How::Board,
            ("UserBreak", _) => How::SkipCamera,
            _ => return Err(None),
        })
    }

    /// Bring `asked` about as a player does; what is to be said of it, or why nothing came.
    fn bring(&mut self, how: How, asked: &Asked) -> Result<String, String> {
        if matches!(how, How::Use | How::Shoot) && self.gameplay().is_hidden(asked.0) {
            return Err("it is hidden".into());
        }
        // While a camera plays he can do nothing but skip it.
        let end = self.d.time() + 60.0;
        while how != How::SkipCamera
            && self.d.time() < end
            && self.d.on_level()
            && self.gameplay().current_camera().is_some()
        {
            self.wait(0.2);
        }
        match how {
            How::WalkIn => self.walk_in(asked),
            How::Carry => self.carry(asked),
            How::Use => self.look_and_use(asked, false),
            How::Take => self.look_and_use(asked, true),
            How::Shoot => self.shoot(asked),
            How::Pick => self.pick(asked),
            How::Board => self.board(asked),
            How::SkipCamera => {
                self.d.set_firing(true);
                self.frame();
                self.d.set_firing(false);
                self.wait(0.2);
                if self.came(asked) > 0 {
                    Ok("pressed fire".into())
                } else {
                    Err(format!(
                        "camera {:?}",
                        self.gameplay().current_camera().map(|c| c.entity)
                    ))
                }
            }
        }
    }

    fn area(&self, id: EntityId) -> Option<TriggerArea> {
        self.gameplay()
            .trigger_areas()
            .find(|(a, _)| *a == id)
            .map(|(_, a)| a.clone())
    }

    fn walk_in(&mut self, asked: &Asked) -> Result<String, String> {
        let area = self.area(asked.0).ok_or("no such area")?;
        let half = half_size(&area);
        let spots = places_in(self.world(), &area);
        let Some(&middle) = spots.first() else {
            self.d.teleport(area.position - Vec3::Y);
            self.wait(0.1);
            let word = if self.came(asked) > 0 {
                "IN THE AIR"
            } else {
                "NOT EVEN IN THE AIR"
            };
            if area.players_only && word == "IN THE AIR" {
                return Ok(format!("no floor in it, {word}: he flies there, or rides"));
            }
            // That was the tool, not something that flies there.
            self.d.events.clear();
            self.d.objects.clear();
            return Err(format!(
                "no floor in it, {word}: half size {half:.1}, players only {}, activated {}",
                area.players_only, area.activated
            ));
        };
        let mut tried = 0;
        for &spot in [middle]
            .iter()
            .chain(spots.iter().skip(1).step_by(7).take(4))
        {
            for from in ways_in(self.world(), &area, spot).into_iter().take(2) {
                tried += 1;
                if self.walk(Some(from), spot, asked, 0) {
                    let far = from.distance(spot);
                    return Ok(format!("walked {far:.1} m in from {from:.1}"));
                }
                if !self.d.on_level() {
                    return Ok("the level was left".into());
                }
            }
        }
        self.d.teleport(middle);
        self.wait(0.3);
        if self.came(asked) > 0 {
            return Ok(format!("PUT IN at {middle:.1}, {tried} walks failed"));
        }
        let now = self.area(asked.0);
        Err(format!(
            "{} places, {tried} walks; middle {:.1}, half size {half:.1}, players only {}, \
             activated {:?}, last {:?}, player at {:.1}",
            spots.len(),
            area.position,
            area.players_only,
            now.as_ref().map(|a| a.activated),
            now.and_then(|a| a.last_activator),
            self.d.session().feet()
        ))
    }

    /// Points of a thing worth looking at.
    fn aims(&self, id: EntityId) -> Vec<Vec3> {
        aims_of(self.gameplay(), id)
    }

    /// Stand round it, look at it and press the use key.
    fn look_and_use(&mut self, asked: &Asked, take: bool) -> Result<String, String> {
        let aims = self.aims(asked.0);
        let &at = aims.last().ok_or("it is nowhere")?;
        let at = at + Vec3::Y * 0.5;
        let places = places_round(self.world(), at, &[1.0, 1.5, 2.2, 3.0, 3.8]);
        let mut pressed = 0;
        for &feet in &places {
            self.d.teleport(feet);
            // Nothing is taken from under one's own feet; from other places he may see it better.
            let most = pressed + 3;
            for &aim in &aims {
                self.d.playing_mut().session.look_at(aim);
                let session = self.d.session();
                let there = if take {
                    let camera = session.camera();
                    session
                        .gameplay()
                        .takeable_prop(camera.position, camera.forward(), session.usage_reach())
                        .is_some_and(|(_, prop)| prop == asked.0)
                } else {
                    session.usable_in_view()
                };
                if !there || pressed >= most.min(24) {
                    continue;
                }
                pressed += 1;
                self.frame();
                if self.d.playing().is_none() {
                    return Ok("the level was left".into());
                }
                self.d.playing_mut().session.look_at(aim);
                self.press_use();
                if self.came(asked) > 0 {
                    let far = feet.distance(at);
                    return Ok(format!("used from {far:.1} m, {feet:.1}"));
                }
                if asked.1 == "BeenThrown" && self.gameplay().carried_prop().is_some() {
                    self.d.set_firing(true);
                    self.wait(0.6);
                    self.d.set_firing(false);
                    self.wait(0.2);
                    if self.came(asked) > 0 {
                        return Ok(format!("thrown from {feet:.1}"));
                    }
                }
                self.d.teleport(feet);
            }
        }
        let g = self.gameplay();
        let mut stops = BTreeSet::new();
        for &feet in places.iter().take(12) {
            let eye = feet + Vec3::Y * 1.6;
            let way = at - Vec3::Y * 0.5 - eye;
            let all = ss2_physics::ballistics::ignore_collider(None);
            let far = way.length();
            let hit = ss2_physics::ballistics::ray_hit(self.world(), eye, way / far, far, &all);
            stops.insert(hit.map_or("nothing".to_string(), |h| {
                let near = far - h.distance;
                let by = h.collider.map(|c| self.what(EntityId::from_u64(c.0)));
                format!("{by:?} {near:.1} m before it")
            }));
        }
        Err(format!(
            "{} places, pressed at {pressed}; usage on {}, hidden {}; view stopped by {stops:?}; {}",
            places.len(),
            g.usage_enabled(asked.0),
            g.is_hidden(asked.0),
            self.shape_of(asked.0),
        ))
    }

    fn hold_weapon(&mut self, index: u16) {
        super::sweep::give_everything(&mut self.d);
        self.d.a.request_weapon_switch(SwitchRequest::Index(index));
        let end = self.d.time() + 3.0;
        while self.d.time() < end && self.frame() {
            let held = |p: &Playing| p.weapons.as_ref().and_then(PlayerWeapons::current);
            if self.d.playing().and_then(held) == Some(index) {
                break;
            }
        }
    }

    /// What there is to hit of a static model or a prop.
    fn shape_of(&self, id: EntityId) -> String {
        let g = self.gameplay();
        if let Some(prop) = g.prop(id) {
            return format!("a prop, there {}", prop.present());
        }
        let breaks = g.static_breakable(id).map(|b| (b.damageable(), b.bounds()));
        let scene = self.d.session().scene();
        let is = |serial: Option<u32>| serial.and_then(|s| g.static_model_by_serial(s)) == Some(id);
        let mut out = format!("breaks {breaks:?}");
        for (list, apart) in [(&scene.instances, ""), (&scene.movable.instances, " apart")] {
            for i in list.iter().filter(|i| is(i.entity)) {
                let model = &scene.models[i.model as usize];
                let hull = model.collision.as_ref().map(|c| c.positions.len());
                let (name, solid) = (&model.name, i.collidable);
                out += &format!("; {name}{apart}, solid {solid}, hull points {hull:?}");
            }
        }
        let animated = &scene.movable.skinned_instances;
        for (list, apart) in [(&scene.skinned_instances, ""), (animated, " apart")] {
            for i in list.iter().filter(|i| is(i.entity)) {
                let model = &scene.skinned_models[i.model as usize];
                let hull = model.collision.as_ref().map(|c| c.positions.len());
                let (name, solid) = (&model.name, i.collidable);
                out += &format!("; {name}{apart} animated, solid {solid}, hull points {hull:?}");
            }
        }
        out
    }

    fn shoot(&mut self, asked: &Asked) -> Result<String, String> {
        let aims = self.aims(asked.0);
        let &aim = aims.first().ok_or("it is nowhere")?;
        let mut shot = 0;
        let bounds = self
            .gameplay()
            .static_breakable(asked.0)
            .map(|b| b.bounds());
        let size = bounds.map_or(0.0, |b| b.half_extents().length());
        let places = places_to_shoot(self.world(), aim, size);
        // The minigun, then rockets.
        for weapon in [MINIGUN, 6] {
            self.hold_weapon(weapon);
            for &(feet, stands) in &places {
                if self.gameplay().is_hidden(asked.0) {
                    return Err(format!("it went away as he came near, {shot} places"));
                }
                shot += 1;
                self.d.teleport(feet);
                // A house takes a lot of rockets.
                let end = self.d.time() + if weapon == MINIGUN { 2.0 } else { 8.0 };
                while self.d.time() < end && self.d.on_level() && self.came(asked) == 0 {
                    if !stands {
                        self.d.teleport(feet);
                    }
                    // Its foot, its middle, its head: what of it is solid is not known here.
                    let turn = (self.d.time() * 3.0) as usize;
                    let at = aim_of(self.gameplay(), asked.0, turn).unwrap_or(aim);
                    self.d.playing_mut().session.look_at(at);
                    self.d.set_firing(true);
                    self.frame();
                }
                self.d.set_firing(false);
                if self.came(asked) > 0 {
                    let far = feet.distance(aim);
                    let from = if stands { "from" } else { "FROM THE AIR," };
                    if weapon == MINIGUN {
                        // An enemy's shot may have been quicker.
                        let breakable = self.gameplay().static_breakable(asked.0);
                        let by = match breakable.and_then(|b| b.last_damager()) {
                            Some(by) if by != ss2_game::projectile::TargetId(0) => ", NOT BY HIM",
                            _ => "",
                        };
                        return Ok(format!("minigun {from} {far:.1} m{by}"));
                    }
                    let shape = self.shape_of(asked.0);
                    return Ok(format!("ONLY ROCKETS, {from} {far:.1} m: {shape}"));
                }
            }
        }
        Err(format!(
            "shot from {shot} places at {aim:.1}; {}",
            self.shape_of(asked.0)
        ))
    }

    /// The items `id` stands for: itself, or those a spawner made that lie there now.
    fn items_of(&self, id: EntityId) -> Vec<(EntityId, Vec3)> {
        let net = self.gameplay().replica_capture();
        net.items
            .iter()
            .filter(|i| i.id == id || i.spawner == id)
            .map(|i| (i.id, i.position))
            .collect()
    }

    /// Walk over an item; whether it is gone, and how.
    fn walk_over(&mut self, id: EntityId, at: Vec3) -> Option<&'static str> {
        let nobody = (EntityId::NULL, String::new());
        let gone = |t: &Self| t.gameplay().alive_items().all(|i| i.entity != id);
        let round = places_round(self.world(), at, &[2.0, 1.2]);
        let near: Vec<Vec3> = round
            .into_iter()
            .filter(|p| (p.y - at.y).abs() < 1.6 && sees(self.world(), *p + Vec3::Y, at, 0.6))
            .take(3)
            .collect();
        for from in near {
            self.walk(Some(from), at, &nobody, 0);
            if self.d.playing().is_none() || gone(self) {
                return Some("walked over");
            }
        }
        let below = stand_at(self.world(), at.x, at.z, at.y + 0.5, 4.0);
        if let Some(feet) = below {
            self.d.teleport(feet);
            self.wait(0.2);
            if gone(self) {
                return Some("STOOD AT");
            }
            let key = KeyCode::Space;
            self.d.key(key, true);
            self.wait(0.8);
            self.d.key(key, false);
            if gone(self) {
                return Some("JUMPED AT");
            }
        }
        // No floor to stand on there: he slides or falls past it.
        self.d.teleport(at + Vec3::Y);
        self.wait(0.5);
        if gone(self) {
            return Some("FELL PAST");
        }
        self.d.teleport(at - Vec3::Y * 0.8);
        self.wait(0.1);
        gone(self).then_some("PUT AT")
    }

    /// Why the item `id` stays though he was just put into it.
    fn why_it_stays(&self, id: EntityId) -> String {
        let Some(playing) = self.d.playing() else {
            return "the level is over".into();
        };
        let feet = playing.session.feet();
        let hull = PlayerHull::standing(feet);
        let g = self.gameplay();
        let Some(item) = g.alive_items().find(|i| i.entity == id) else {
            return "it is gone now".into();
        };
        if ss2_game::items::touches_item(item.model_transform, &item.hull, &hull) {
            return "he touches it and does not need it".into();
        }
        let middle = item.position + Vec3::Y;
        let round = [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::NEG_Y,
            Vec3::Y,
        ];
        let round: Vec<String> = round
            .iter()
            .map(|&way| {
                let all = ss2_physics::ballistics::ignore_collider(None);
                let hit = ss2_physics::ballistics::ray_hit(self.world(), middle, way, 9.0, &all);
                hit.map_or("free".to_string(), |h| {
                    let by = h.collider.map(|c| self.what(EntityId::from_u64(c.0)));
                    format!("{:.1} m {}", h.distance, by.unwrap_or_default())
                })
            })
            .collect();
        format!("he came to {feet:.1}; round it, +x -x +z -z down up: {round:?}")
    }

    /// Whether the tool was asked for `id`: by a part of its name, or by `#` and its number.
    fn wanted(&self, id: EntityId) -> bool {
        self.asks.only.as_ref().is_none_or(|only| {
            let (name, number) = (self.gameplay().entity_name(id), format!("#{}", id.index()));
            only.split(',')
                .any(|only| number == only || name.is_some_and(|n| n.contains(only)))
        })
    }

    /// How far the nearest place to stand is from `at`: aside and below, metres.
    fn nearest_floor(&self, at: Vec3) -> String {
        let far = [0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0];
        let mut places = places_round(self.world(), at, &far);
        places.sort_by(|a, b| a.distance(at).total_cmp(&b.distance(at)));
        places.first().map_or("no floor near".into(), |p| {
            let aside = city::flat(*p, at);
            format!(
                "nearest floor {aside:.1} m aside, {:.1} m below",
                at.y - p.y
            )
        })
    }

    fn pick(&mut self, asked: &Asked) -> Result<String, String> {
        self.d.refill = (50.0, 0.0);
        let mut picked = Vec::new();
        let end = self.d.time() + 15.0;
        while self.d.time() < end && self.d.playing().is_some() && self.came(asked) == 0 {
            let Some((id, at)) = self.items_of(asked.0).into_iter().next() else {
                self.wait(0.5);
                continue;
            };
            match self.walk_over(id, at) {
                Some(how) => picked.push(how),
                // Not needed (he has as much as he can carry): it stays, and says so all the same.
                None if self.came(asked) > 0 => picked.push("touched, not needed"),
                None => {
                    let why = self.why_it_stays(id);
                    return Err(format!("the item at {at:.1} stays where it is: {why}"));
                }
            }
        }
        self.d.refill_to_the_most();
        if self.came(asked) > 0 {
            let count = picked.len();
            picked.dedup();
            Ok(format!("{count} items, {picked:?}"))
        } else {
            Err(format!("{} items picked, more is waited for", picked.len()))
        }
    }

    fn board(&mut self, asked: &Asked) -> Result<String, String> {
        let ride = asked.0;
        let seat = self.gameplay().open_seat(ride).ok_or("no free seat")?;
        let at = self.gameplay().seat_point(ride, seat).ok_or("no seat")?;
        for feet in places_round(self.world(), at, &[2.0, 3.0, 1.2, 4.0]) {
            self.d.teleport(feet);
            self.d.playing_mut().session.look_at(at);
            if self.d.session().ride_to_enter() != Some(ride) {
                continue;
            }
            self.frame();
            self.d.playing_mut().session.look_at(at);
            // In the seat he will be elsewhere and look elsewhere.
            self.pressed_at = Some(self.stand());
            self.press_use();
            self.wait(2.0);
            if self.d.session().riding() == Some(ride) {
                return if asked.1.is_empty() || self.came(asked) > 0 {
                    Ok(format!("boarded from {:.1} m", feet.distance(at)))
                } else {
                    Err("sits in it".into())
                };
            }
        }
        Err(format!("cannot be boarded, seat at {at:.1}"))
    }

    /// Where a prop is now.
    fn prop_at(&self, prop: EntityId) -> Vec3 {
        let prop = self.gameplay().prop(prop);
        prop.map_or(Vec3::ZERO, |p| p.drawn_transform().w_axis.truncate())
    }

    /// Bring one of the props the area waits for into it: in the hands, by standing on it (a
    /// pressure plate), or by pushing it along.
    fn carry(&mut self, asked: &Asked) -> Result<String, String> {
        let area = self.area(asked.0).ok_or("no such area")?;
        let props: Vec<EntityId> = area
            .registered
            .iter()
            .copied()
            .filter(|&r| self.gameplay().prop(r).is_some_and(|p| p.present()))
            .collect();
        let half = half_size(&area);
        let mut why = vec![format!(
            "half size {half:.2}, {:.3?} at {:.3}",
            area.shape, area.position
        )];
        for &prop in props.iter().take(4) {
            let what = self.what(prop);
            let taken = self.look_and_use(&(prop, "BeenTaken".into()), true);
            if self.came(asked) > 0 {
                return Ok(format!("{what} was there as it was taken"));
            }
            if self.gameplay().carried_prop() == Some(prop) {
                return self.carry_in(asked, &area, prop, &what);
            }
            why.push(format!("{what} not taken: {taken:?}"));
        }
        for &prop in props.iter().take(4) {
            let what = self.what(prop);
            let at = self.prop_at(prop);
            if let Some(feet) = stand_at(self.world(), at.x, at.z, at.y + 3.0, 5.0) {
                self.d.teleport(feet);
                self.wait(2.0);
                if self.came(asked) > 0 {
                    return Ok(format!("stood on {what}"));
                }
                self.d.key(KeyCode::Space, true);
                self.wait(0.2);
                self.d.key(KeyCode::Space, false);
                self.wait(1.5);
                if self.came(asked) > 0 {
                    return Ok(format!("jumped on {what}"));
                }
                let hulls = self.gameplay().prop(prop).map(|p| {
                    let hulls = p.hulls().iter();
                    hulls
                        .map(|h| format!("{:.3} {:.3?}", h.position, h.shape()))
                        .collect::<Vec<_>>()
                });
                why.push(format!(
                    "{what} stood on, its hulls {hulls:?}, he at {:.2}",
                    self.d.session().feet()
                ));
            }
            self.push(asked, prop, area.position);
            if self.came(asked) > 0 {
                return Ok(format!("pushed {what} in"));
            }
            let now = self.prop_at(prop);
            let moved = now.distance(at);
            why.push(format!("{what} pushed {moved:.1} m, now at {now:.1}"));
        }
        Err(format!("{why:?}"))
    }

    /// Walk what he holds into the area, or hold it there from outside.
    fn carry_in(
        &mut self,
        asked: &Asked,
        area: &TriggerArea,
        prop: EntityId,
        what: &str,
    ) -> Result<String, String> {
        let spots = places_in(self.world(), area);
        let from = spots.first().map(|&spot| {
            let from = ways_in(self.world(), area, spot).first().copied();
            (from.unwrap_or(spot), spot)
        });
        // The prop comes after him at its own speed, however far he was put.
        let wait_at = from.map_or(area.position + Vec3::X * 3.0, |(from, _)| from);
        let end = self.d.time() + 60.0;
        while self.d.time() < end && self.d.on_level() && self.came(asked) == 0 {
            self.d.teleport(wait_at);
            self.d.playing_mut().session.look_at(area.position);
            self.wait(0.2);
            if self.prop_at(prop).distance(wait_at) < 5.0 {
                break;
            }
        }
        if self.came(asked) > 0 {
            return Ok(format!("{what} came in after him"));
        }
        if let Some((_, spot)) = from
            && self.walk(None, spot, asked, 0)
        {
            return Ok(format!("carried {what} in"));
        }
        // How far before him it hangs is its own; a hoop is smaller than the error.
        let mut nearest = (f32::MAX, Vec3::ZERO);
        for k in 0..40 {
            let angle = k as f32 * std::f32::consts::TAU / 8.0;
            let far = [2.0, 1.5, 1.0, 2.5, 3.0][k / 8];
            let away = Vec3::new(angle.cos(), 0.0, angle.sin()) * far;
            self.d.teleport(area.position + away - Vec3::Y * 1.3);
            for _ in 0..12 {
                self.d.playing_mut().session.look_at(area.position);
                self.frame();
                if self.came(asked) > 0 {
                    return Ok(format!("HELD {what} into it"));
                }
                let now = self.prop_at(prop);
                if now.distance(area.position) < nearest.0 {
                    nearest = (now.distance(area.position), now);
                }
            }
        }
        let held = self.gameplay().carried_prop() == Some(prop);
        if held {
            match self.throw_in(asked, area.position, prop) {
                Ok(how) => return Ok(format!("{what} {how}")),
                Err(best) if best.0 < nearest.0 => nearest = best,
                Err(_) => {}
            }
        }
        Err(format!(
            "carried {what} (still held: {held}), at best {:.2} m from its middle, at {:.2}; {:.2?}, half size {:.1}, {} places",
            nearest.0,
            nearest.1,
            area.shape,
            half_size(area),
            spots.len()
        ))
    }

    /// Throw what he holds at `goal` from several sides, distances and heights of aim; how it
    /// went in, or how near its middle came to `goal` and where that was.
    fn throw_in(
        &mut self,
        asked: &Asked,
        goal: Vec3,
        prop: EntityId,
    ) -> Result<String, (f32, Vec3)> {
        let before = self.state();
        let mut nearest = (f32::MAX, goal);
        for k in 0..8 * 4 * 14 {
            let angle = (k / 56) as f32 * std::f32::consts::TAU / 8.0;
            let far = [4.0, 3.0, 5.5, 7.0][k / 14 % 4];
            let up = (k % 14) as f32 * 5.0 + 15.0;
            let away = Vec3::new(angle.cos(), 0.0, angle.sin());
            let spot = goal + away * far;
            let Some(feet) = stand_at(self.world(), spot.x, spot.z, goal.y, 8.0) else {
                continue;
            };
            self.put(&before);
            self.d.teleport(feet);
            let (sin, cos) = up.to_radians().sin_cos();
            let look = |t: &mut Self| {
                let session = &mut t.d.playing_mut().session;
                let eye = session.feet() + Vec3::Y * 1.6;
                session.look_at(eye + (Vec3::Y * sin - away * cos) * 20.0);
            };
            // It has to come after him first.
            for _ in 0..40 {
                look(self);
                self.frame();
            }
            self.d.set_firing(true);
            for step in 0..150 {
                if step == 12 {
                    self.d.set_firing(false);
                }
                look(self);
                self.frame();
                if self.came(asked) > 0 {
                    return Ok(format!("THROWN in from {far:.1} m at {up:.0} degrees"));
                }
                let now = self.prop_at(prop);
                if now.distance(goal) < nearest.0 {
                    nearest = (now.distance(goal), now);
                }
            }
            self.d.set_firing(false);
        }
        self.put(&before);
        Err(nearest)
    }

    /// Push `prop` towards `goal` for some seconds, from behind it.
    fn push(&mut self, asked: &Asked, prop: EntityId, goal: Vec3) {
        let end = self.d.time() + 12.0;
        while self.d.time() < end && self.d.on_level() && self.came(asked) == 0 {
            let at = self.prop_at(prop);
            let on = Vec3::new(goal.x - at.x, 0.0, goal.z - at.z).normalize_or_zero();
            let feet = self.d.session().feet();
            let to_prop = Vec3::new(at.x - feet.x, 0.0, at.z - feet.z);
            let behind = to_prop.length() < 2.5 && to_prop.normalize_or_zero().dot(on) > 0.7;
            if !behind {
                let back = at - on * 1.8;
                let Some(back) = stand_at(self.world(), back.x, back.z, at.y + 1.5, 4.0) else {
                    break;
                };
                self.d.teleport(back);
            }
            let eye = self.d.session().camera().position;
            let to = Vec3::new(at.x + on.x, eye.y, at.z + on.z);
            self.d.playing_mut().session.look_at(to);
            self.d.set_walking(true);
            self.frame();
        }
        if self.d.playing().is_some() {
            self.d.set_walking(false);
        }
    }

    /// The events a player could bring about that the scripts wait for now.
    fn asked_now(&self) -> Vec<Asked> {
        let mut all = self.gameplay().macros().awaited_events();
        all.retain(|(id, _)| self.wanted(*id));
        all
    }

    fn found(&self) -> BTreeSet<EntityId> {
        let secrets = self.gameplay().secrets();
        secrets.filter(|s| s.1).map(|s| s.0).collect()
    }

    /// What the scripts changed since `before`: doors, movers, fields, what shows; the characters
    /// that came are counted.
    fn changes(&self, before: &super::starts::States) {
        let now = super::starts::states(&self.d);
        let (mut told, mut came, mut who) = (0, 0, Vec::new());
        let gone = |id: &EntityId| !now.contains_key(id) && self.gameplay().puppet(*id).is_none();
        let ends = before.keys().filter(|id| gone(id)).map(|id| (id, "-"));
        for (id, state) in now.iter().map(|(id, s)| (id, s.as_str())).chain(ends) {
            let old = before.get(id).map_or("-", String::as_str);
            if old == state {
                continue;
            }
            if self.gameplay().puppet(*id).is_some() {
                came += 1;
                if came <= 3 && !gone(id) {
                    who.push(self.what(*id));
                }
            } else if told < 10 {
                told += 1;
                eprintln!("ANSWERS    {}: {old} -> {state}", self.what(*id));
            }
        }
        if came > 0 {
            eprintln!("ANSWERS    {came} characters came: {who:?}");
        }
    }

    /// Kill whom a script waits to see dead though he is no enemy (a guard who sleeps, a Santa).
    fn kill_awaited(&mut self) {
        use ss2_game::projectile::{DamageHit, DamageType, TargetId};
        let deaths = ["Died", "OneKilled", "GroupKilled", "AllKilled"];
        let g = self.d.playing_mut().session.gameplay_mut();
        let mut awaited: BTreeSet<EntityId> = g
            .macros()
            .awaited_events()
            .into_iter()
            .filter(|(_, event)| deaths.contains(&event.as_str()))
            .map(|(id, _)| id)
            .collect();
        let there = g.replica_capture().puppets;
        let made = there.iter().filter(|p| awaited.contains(&p.spawner));
        let made: Vec<EntityId> = made.map(|p| p.id).collect();
        awaited.extend(made);
        awaited.retain(|&id| g.puppet(id).is_some_and(|p| p.present()));
        let whom: Vec<String> = awaited.iter().map(|&id| self.what(id)).collect();
        if !whom.is_empty() {
            eprintln!("ANSWERS    he kills, for a script: {whom:?}");
        }
        let g = self.d.playing_mut().session.gameplay_mut();
        for target in g.damage_targets_mut() {
            let id = target.target_id().0.checked_sub(1).map(EntityId::from_u64);
            if id.is_some_and(|id| awaited.contains(&id)) {
                let point = target.position();
                target.receive_damage(DamageHit {
                    impulse: None,
                    amount: 1.0e9,
                    damage_type: DamageType::Piercing,
                    dealer: TargetId(0),
                    direction: Vec3::X,
                    point,
                });
            }
        }
    }

    fn chapter_now(&self) -> String {
        let g = self.gameplay();
        let name = g.current_chapter().and_then(|c| g.entity_name(c));
        name.unwrap_or("?").to_owned()
    }
}

/// What a whole level showed, over its chapters.
#[derive(Default)]
struct Found {
    answered: BTreeSet<Asked>,
    silent: BTreeMap<Asked, String>,
    listened: BTreeSet<Asked>,
    tries: BTreeMap<Asked, u32>,
    seen: BTreeSet<Asked>,
    secrets: BTreeSet<EntityId>,
    /// What leaves the chapter or kills him.
    ends: BTreeSet<Asked>,
    /// What brings the next chapter.
    turns: BTreeSet<Asked>,
}

/// Where the player was and where he looked as the event came.
#[derive(Clone, Copy)]
struct Stand {
    feet: Vec3,
    then: Vec3,
    yaw: f32,
    pitch: f32,
    /// What he held.
    weapon: Option<u16>,
}

/// The second player of a team.
const GUEST: PlayerSlot = PlayerSlot(1);

impl Try<'_> {
    fn stand(&mut self) -> Stand {
        // Where he is now if nothing came of it yet.
        let playing = self.d.playing_mut();
        let weapon = playing.weapons.as_ref().and_then(PlayerWeapons::current);
        let session = &mut playing.session;
        let (yaw, pitch) = session.turn_view(ss2_core::math::Vec2::ZERO);
        Stand {
            feet: self.stood.map_or(session.feet(), |s| s.0),
            then: self.stood.map_or(session.feet(), |s| s.1),
            yaw,
            pitch,
            weapon,
        }
    }

    /// Whether the event comes as well when a guest of a team is where the lone player was (the
    /// host's player stays where the state has him), and whom the area names for it.
    fn guest(&mut self, how: How, asked: &Asked, at: Stand) -> String {
        let press = match how {
            How::WalkIn | How::Pick => 0,
            How::Use | How::Take | How::Board => pressed::USE,
            How::SkipCamera => pressed::SKIP_CAMERA,
            How::Shoot => 0,
            How::Carry => return "not tried".into(),
        };
        let App { phase, levels, .. } = &mut self.d.a;
        let (Some(Phase::Playing(playing)), Some(vfs)) = (phase, levels.vfs()) else {
            return "SILENT: not playing".into();
        };
        let Playing {
            session,
            weapons,
            weapon_cache,
            ..
        } = &mut **playing;
        // He holds what the lone player held.
        let mut carry = ss2_game::chapter_start::carry_of(weapons.as_ref(), 300.0, 300.0);
        let weapon = (at.weapon).or_else(|| weapons.as_ref().and_then(PlayerWeapons::current));
        if let Some(weapon) = weapon {
            // The tool may have put it in his hands; it is not his.
            carry.weapons.entry(weapon.to_string()).or_insert(1);
            carry.preferred_weapon = Some(weapon.to_string());
        }
        if how == How::Pick {
            // What the lone player took may have filled his; one who needs nothing takes nothing.
            (carry.health, carry.armor) = (50, 0);
            carry.ammo.clear();
        }
        let mut hands = crate::seat_weapons::SeatWeapons::with_team(vec![("guest".into(), carry)]);
        if !session.seat_player(GUEST, "guest") {
            return "SILENT: no seat".into();
        }
        let dt = DT.as_secs_f32();
        for _ in 0..3600 {
            if how == How::SkipCamera || session.gameplay().current_camera().is_none() {
                break;
            }
            CoopHost::step(session, &[], dt);
        }
        let _ = session.as_seat(GUEST, |s| s.teleport(at.feet));
        let _ = session.gameplay_mut().take_event_log();
        let net = session.gameplay().replica_capture();
        let mut lying: Vec<Vec3> = net
            .items
            .iter()
            .filter(|i| how == How::Pick && (i.id == asked.0 || i.spawner == asked.0))
            .map(|i| i.position)
            .collect();
        let mut came = Vec::new();
        // A second press would put him out of his seat.
        let presses = |step: i32| match how {
            How::Board => step == 20,
            // It may be about to end.
            How::SkipCamera => step % 40 == 1,
            _ => step % 40 == 20,
        };
        let mut moved = 0.0_f32;
        // By weapon.
        let mut shots = std::collections::BTreeMap::new();
        for step in 0..if how == How::Shoot { 1020 } else { 240 } {
            // An item can hang where only a jump reaches it.
            if step < 10 && how == How::Pick {
                let feet = if step < 5 { at.feet } else { at.then };
                let _ = session.as_seat(GUEST, |s| s.teleport(feet));
            } else if step % 10 == 0
                && let Some(next) = lying.pop()
            {
                // The others of a group.
                let _ = session.as_seat(GUEST, |s| s.teleport(next));
            }
            let (mut yaw, mut pitch) = (at.yaw, at.pitch);
            // It may walk.
            if how == How::Shoot
                && let Some(aim) = aim_of(session.gameplay(), asked.0, step as usize / 20)
                && let Some(view) = session.as_seat(GUEST, |s| {
                    s.look_at(aim);
                    s.turn_view(ss2_core::math::Vec2::ZERO)
                })
            {
                (yaw, pitch) = view;
            }
            let input = NetInput {
                yaw,
                pitch,
                pressed: if presses(step) { press } else { 0 },
                // A pulled trigger keeps the weapon he came in with.
                buttons: if how == How::Shoot && step > 120 {
                    held::FIRE
                } else {
                    0
                },
                weapon: weapon.map_or(0, |w| w as u8 + 1),
                ..NetInput::default()
            };
            let inputs = [(PlayerSlot::HOST, NetInput::default()), (GUEST, input)];
            CoopHost::step(session, &inputs, dt);
            hands.step(session, weapon_cache, vfs, dt);
            if step == 0
                && how == How::Shoot
                && let Some(weapons) = hands.of_mut(GUEST)
            {
                // Many a chapter takes away what a player comes in with.
                super::sweep::every_weapon(weapons);
            }
            for (_, weapon, count) in hands.take_fired() {
                *shots.entry(weapon).or_insert(0) += count;
            }
            for (name, object) in session.gameplay_mut().take_event_log() {
                if name == asked.1 && object == Some(asked.0) {
                    came.push(step);
                }
            }
            if !came.is_empty() {
                break;
            }
            if let Some(feet) = session.as_seat(GUEST, |s| s.feet()) {
                moved = moved.max(feet.distance(at.feet));
            }
        }
        let g = session.gameplay();
        let stops = views_of(g, session.collision_world(), at.feet, asked.0);
        let by = g
            .trigger_areas()
            .find(|(id, _)| *id == asked.0)
            .map(|(_, a)| {
                a.last_activator
                    .and_then(ss2_game::entities::player_slot_of)
            });
        let carrier = g.carried_prop().map(|_| g.carrier_slot());
        session.unseat_player(GUEST);
        match (came.first(), by, how) {
            (None, ..) => {
                let mut out = format!("SILENT for a guest, who got {moved:.1} m away");
                if how == How::Shoot {
                    out += &format!(" and fired {shots:?}; his view: {stops:?}");
                }
                out
            }
            (Some(_), Some(who), How::WalkIn) if who != Some(1) => {
                format!("a guest set it off, but the area names {who:?}")
            }
            (Some(_), _, How::Take) if carrier != Some(1) && asked.1 == "BeenTaken" => {
                format!("a guest took it, but {carrier:?} holds it")
            }
            (Some(step), ..) => format!("ok for a guest at step {step}"),
        }
    }
}

/// Try what the scripts wait for in one chapter, and what they wait for after that.
fn chapter(t: &mut Try, all: &mut Found) {
    let here = format!("{}/{}", t.level, t.chapter.as_deref().unwrap_or("-"));
    let begun = Instant::now();
    t.wait(2.0);
    if t.d.playing().is_none() {
        eprintln!("ANSWERS {here}: the level was left at once");
        return;
    }
    eprintln!("ANSWERS ==== {here}: chapter {}", t.chapter_now());
    let mut queue = VecDeque::from([Node {
        state: t.state(),
        path: String::new(),
    }]);
    let mut tried: BTreeSet<Asked> = BTreeSet::new();
    // What stayed silent in two chapters is not tried in every other.
    let given_up = |all: &Found, a: &Asked| all.tries.get(a).is_some_and(|n| *n >= 2);
    let mut kills = 0;
    let mut played = 0.0;
    while let Some(node) = queue.pop_front() {
        t.put(&node.state);
        let asked = t.asked_now();
        all.listened.extend(asked.iter().cloned());
        let could: BTreeSet<Asked> = asked.iter().filter(|a| t.how(a).is_ok()).cloned().collect();
        for asked in &asked {
            if tried.contains(asked)
                || all.answered.contains(asked)
                || given_up(all, asked)
                || played > t.asks.seconds
            {
                continue;
            }
            t.put(&node.state);
            let how = match t.how(asked) {
                Ok(how) => how,
                Err(why) => {
                    if let Some(why) = why {
                        all.silent.entry(asked.clone()).or_insert(why);
                    }
                    continue;
                }
            };
            tried.insert(asked.clone());
            *all.tries.entry(asked.clone()).or_default() += 1;
            let what = t.what(asked.0);
            let (secrets, chapter, deaths) = (t.found(), t.chapter_now(), t.d.session().deaths());
            let before = super::starts::states(&t.d);
            let start = t.d.time();
            t.asking = asked.clone();
            t.stood = None;
            t.pressed_at = None;
            let result = t.bring(how, asked);
            let after = t.d.time() - start;
            let label = format!("{here}{} {how:?} {}@{what}", node.path, asked.1);
            if let Err(why) = &result {
                played += after;
                eprintln!("ANSWERS SILENT {label}: {why}");
                all.silent.insert(asked.clone(), why.clone());
                continue;
            }
            all.answered.insert(asked.clone());
            all.silent.remove(asked);
            let stand =
                t.d.on_level()
                    .then(|| t.pressed_at.unwrap_or_else(|| t.stand()));
            let told = t.d.events.len().saturating_sub(1);
            let end = t.d.time() + t.asks.watch;
            while t.d.time() < end && t.frame() {}
            played += t.d.time() - start;
            let dull = [
                "MarkerReached",
                "Spawned@",
                "SpawneeAvailable",
                "Spawner start",
            ];
            let mut then: Vec<&str> = t.d.events[told.min(t.d.events.len())..]
                .iter()
                .map(|(_, e)| e.as_str())
                .filter(|e| !dull.iter().any(|d| e.contains(d)))
                .take(12)
                .collect();
            then.dedup();
            eprintln!(
                "ANSWERS ok {label} after {after:.1} s, {}; then {then:?}",
                result.unwrap_or_default()
            );
            if t.d.playing().is_none() || t.d.a.level_end.is_some() {
                eprintln!("ANSWERS    and the level ENDS");
                all.ends.insert(asked.clone());
                t.left = true;
                continue;
            }
            t.changes(&before);
            let now = t.found();
            for new in now.difference(&secrets) {
                eprintln!("ANSWERS    and the secret {} is FOUND", t.what(*new));
            }
            all.secrets.extend(now);
            if t.chapter_now() != chapter {
                eprintln!("ANSWERS    and the chapter is {}", t.chapter_now());
                all.turns.insert(asked.clone());
            }
            if t.d.session().deaths() != deaths {
                eprintln!("ANSWERS    and he DIED");
                all.ends.insert(asked.clone());
            }
            let next = t.asked_now();
            // New to wait for, or something that can be done only now.
            let new = |a: &Asked| {
                !all.listened.contains(a)
                    || !could.contains(a)
                        && !all.answered.contains(a)
                        && !tried.contains(a)
                        && !given_up(all, a)
                        && t.how(a).is_ok()
            };
            if next.iter().any(new) {
                queue.push_back(Node {
                    state: t.state(),
                    path: format!("{} > {}@{}", node.path, asked.1, asked.0.index()),
                });
            }
            if let Some(stand) = stand {
                t.put(&node.state);
                let told = t.guest(how, asked, stand);
                if told != "not tried" {
                    eprintln!("ANSWERS guest {label}: {told}");
                }
            }
        }
        // Nothing more a player can do: what the enemies' death brings.
        if queue.is_empty() && kills < t.asks.kills && played < t.asks.seconds {
            kills += 1;
            t.put(&node.state);
            let start = t.d.time();
            let mut quiet = 0;
            while t.d.time() < start + 25.0 && quiet < 8 && t.d.on_level() {
                quiet = if t.d.enemies().is_empty() {
                    quiet + 1
                } else {
                    0
                };
                t.d.playing_mut().session.cheat_kill_all();
                t.wait(0.5);
                if t.d.on_level() {
                    let next = t.asked_now();
                    let new = |a: &Asked| {
                        t.how(a).is_ok()
                            && (!all.listened.contains(a)
                                || !could.contains(a)
                                    && !all.answered.contains(a)
                                    && !tried.contains(a)
                                    && !given_up(all, a))
                    };
                    if next.iter().any(new) {
                        break;
                    }
                }
            }
            played += t.d.time() - start;
            if !t.d.on_level() {
                eprintln!("ANSWERS {here}{} > kills: the level ENDS", node.path);
                t.left = true;
                continue;
            }
            let now = t.found();
            for new in now.difference(&all.secrets) {
                eprintln!("ANSWERS    kills: the secret {} is FOUND", t.what(*new));
            }
            all.secrets.extend(now);
            queue.push_back(Node {
                state: t.state(),
                path: format!("{} > kills to {}", node.path, t.chapter_now()),
            });
        }
    }
    t.note();
    all.seen.append(&mut t.seen);
    eprintln!(
        "ANSWERS {here}: {played:.0} s of play in {:.0} s",
        begun.elapsed().as_secs_f32()
    );
}

/// Whether something is left that may only answer once other things were done, or a secret is not
/// found yet.
fn waits_for_more(all: &Found, secrets: &[EntityId]) -> bool {
    let later = |why: &String| why.contains(" yet") || why.contains("switched it off");
    let open = |(asked, why): (&Asked, &String)| !all.answered.contains(asked) && later(why);
    all.silent.iter().any(open) || secrets.iter().any(|s| !all.secrets.contains(s))
}

/// Do all that can be done in this chapter one thing after another, from one state, and kill who
/// comes: a secret can ask for several things, and an item can lie there only after a fight.
fn one_after_another(t: &mut Try, all: &mut Found) {
    t.wait(2.0);
    let here = format!("{}/{}", t.level, t.chapter.as_deref().unwrap_or("-"));
    let mut done: BTreeSet<Asked> = BTreeSet::new();
    let mut end = t.d.time() + t.asks.seconds.min(120.0);
    let (mut quiet, mut again) = (0, false);
    while t.d.on_level() && t.d.time() < end {
        if quiet == 12 && !again {
            // What was silent may answer now that all the rest is done, and the next chapter come.
            again = true;
            quiet = 0;
            end = t.d.time() + t.asks.seconds.min(60.0);
            done.retain(|a| all.answered.contains(a));
        } else if quiet == 12 {
            break;
        }
        let next = t.asked_now().into_iter().find_map(|a| {
            let how = t.how(&a).ok()?;
            let open = !all.ends.contains(&a) && !done.contains(&a);
            let tried = !all.answered.contains(&a) && all.tries.get(&a).is_some_and(|n| *n > 1);
            (open && (again || !tried && !all.turns.contains(&a))).then_some((a, how))
        });
        if let Some((asked, how)) = next {
            quiet = 0;
            done.insert(asked.clone());
            let result = t.bring(how, &asked);
            if let Err(why) = &result
                && !all.answered.contains(&asked)
            {
                let what = t.what(asked.0);
                eprintln!(
                    "ANSWERS    not yet {here} {how:?} {}@{what}: {why}",
                    asked.1
                );
            }
            if result.is_ok() && all.answered.insert(asked.clone()) {
                all.silent.remove(&asked);
                let what = t.what(asked.0);
                let after = done.len();
                eprintln!(
                    "ANSWERS ok {here} after {after} things {how:?} {}@{what}",
                    asked.1
                );
            }
            t.wait(1.0);
        } else {
            quiet = if t.d.enemies().is_empty() {
                quiet + 1
            } else {
                0
            };
            t.d.playing_mut().session.cheat_kill_all();
            t.kill_awaited();
            t.wait(0.5);
        }
        if !t.d.on_level() {
            break;
        }
        let found = t.found();
        for new in found.difference(&all.secrets) {
            let what = t.what(*new);
            let after = done.len();
            eprintln!("ANSWERS {here}: the secret {what} is FOUND after {after} things");
        }
        all.secrets.extend(found);
    }
}

/// Everything of the level's start that no script asked for: each by itself.
fn things(t: &mut Try, all: &Found) {
    t.wait(1.0);
    let start = t.state();
    let here = t.level.clone();
    let areas: Vec<(EntityId, TriggerArea)> = t
        .gameplay()
        .trigger_areas()
        .filter(|(id, a)| {
            !a.custom && !a.door && !all.answered.contains(&(*id, "Activated".into()))
        })
        .map(|(id, a)| (id, a.clone()))
        .collect();
    for (id, area) in areas {
        if !t.wanted(id) {
            continue;
        }
        t.put(&start);
        if area.activated {
            eprintln!("ANSWERS thing {here} {}: starts switched off", t.what(id));
            continue;
        }
        let asked = (id, "Activated".to_owned());
        match t.walk_in(&asked) {
            Ok(how) if how.starts_with("walked") => {}
            Ok(how) => eprintln!("ANSWERS thing {here} {}: {how}", t.what(id)),
            Err(why) => eprintln!("ANSWERS thing SILENT {here} {}: {why}", t.what(id)),
        }
    }
    t.put(&start);
    let items: Vec<(EntityId, Vec3)> = t
        .gameplay()
        .alive_items()
        .map(|i| (i.entity, i.position))
        .collect();
    let mut left = 0;
    for (n, &(id, _)) in items.iter().enumerate() {
        if !t.wanted(id) {
            continue;
        }
        if n % 8 == 0 {
            t.put(&start);
        }
        t.d.refill = (50.0, 0.0);
        let Some(at) = t
            .gameplay()
            .alive_items()
            .find(|i| i.entity == id)
            .map(|i| i.position)
        else {
            continue;
        };
        let what = t.what(id);
        let weapons = t.d.playing().and_then(|p| p.weapons.clone());
        match t.walk_over(id, at) {
            Some("walked over") => {}
            Some(how) => {
                let floor = t.nearest_floor(at);
                eprintln!("ANSWERS thing {here} {what}: {how}, {floor}");
            }
            None => {
                left += 1;
                let why = t.why_it_stays(id);
                eprintln!("ANSWERS thing SILENT {here} {what}: stays: {why}");
            }
        }
        if t.d.playing().is_some() {
            t.d.playing_mut().weapons = weapons;
        } else {
            t.left = true;
            t.put(&start);
        }
    }
    t.d.refill_to_the_most();
    eprintln!("ANSWERS {here}: {} items, {left} stay", items.len());
    let pads: Vec<EntityId> = t.gameplay().bouncers().map(|(id, _)| id).collect();
    for id in pads {
        if !t.wanted(id) {
            continue;
        }
        t.put(&start);
        let at = t.gameplay().entity_position(id).unwrap_or_default();
        let nobody = (EntityId::NULL, String::new());
        // How far it takes him, and how high.
        let (mut best, mut high) = (0.0_f32, 0.0_f32);
        for from in places_round(t.world(), at, &[3.0, 4.5, 1.2, 0.0])
            .into_iter()
            .take(6)
            .chain([at + Vec3::Y])
        {
            t.walk(Some(from), at, &nobody, 0);
            for _ in 0..40 {
                t.frame();
                if t.d.on_level() {
                    let feet = t.d.session().feet();
                    best = best.max(feet.distance(from));
                    high = high.max(feet.y - from.y.min(at.y));
                }
            }
            if best > 8.0 || high > 2.0 {
                break;
            }
        }
        let word = if best > 8.0 || high > 2.0 {
            "ok"
        } else {
            "SILENT"
        };
        eprintln!(
            "ANSWERS thing {word} {here} pad {}: carried {best:.1} m, {high:.1} m up",
            t.what(id)
        );
    }
    t.put(&start);
    let rides: Vec<EntityId> = t.gameplay().rides().collect();
    for ride in rides {
        if !t.wanted(ride) || t.gameplay().open_seat(ride).is_none() {
            continue;
        }
        match t.board(&(ride, String::new())) {
            Ok(_) => eprintln!("ANSWERS thing ok {here} ride {}", t.what(ride)),
            Err(why) => eprintln!("ANSWERS thing SILENT {here} ride {}: {why}", t.what(ride)),
        }
        t.put(&start);
    }
}

fn level(name: &str, asks: &Asks) {
    let mut all = Found::default();
    let start = |chapter: Option<String>| {
        let mut d = Driver::start_at(name, chapter.as_deref()).expect("game data");
        d.refill_to_the_most();
        Try {
            d,
            level: name.to_owned(),
            chapter,
            asks,
            left: false,
            seen: BTreeSet::new(),
            asking: (EntityId::NULL, String::new()),
            stood: None,
            pressed_at: None,
        }
    };
    let mut t = start(None);
    let g = t.gameplay();
    let chapters: Vec<String> = g
        .chapter_chain()
        .into_iter()
        .skip(1)
        .filter_map(|id| g.entity_name(id).map(str::to_owned))
        .collect();
    let named = g.macros().events_named();
    let secrets: Vec<EntityId> = g.secrets().map(|s| s.0).collect();
    chapter(&mut t, &mut all);
    for next in &chapters {
        t = start(Some(next.clone()));
        chapter(&mut t, &mut all);
    }
    for next in std::iter::once(None).chain(chapters.into_iter().map(Some)) {
        // Several names may belong together.
        let several = asks.only.as_ref().is_none_or(|only| only.contains(','));
        if several && waits_for_more(&all, &secrets) {
            t = start(next);
            one_after_another(&mut t, &mut all);
        }
    }
    t = start(None);
    things(&mut t, &all);
    t = start(None);
    for ((id, event), why) in &all.silent {
        let asked = (*id, event.clone());
        if !all.answered.contains(&asked) {
            let word = if all.seen.contains(&asked) {
                "came without him"
            } else {
                "left"
            };
            eprintln!("ANSWERS {word} {name} {event}@{}: {why}", t.what(*id));
        }
    }
    for (script, id, event) in named {
        let asked = (id, event);
        if !all.listened.contains(&asked) && t.how(&asked) != Err(None) {
            eprintln!(
                "ANSWERS unheard {name} {}@{} in {}",
                asked.1,
                t.what(id),
                t.what(script)
            );
        }
    }
    for id in secrets.iter().filter(|id| !all.secrets.contains(id)) {
        eprintln!("ANSWERS secret not found {name} {}", t.what(*id));
    }
    eprintln!(
        "ANSWERS {name}: {} answered, secrets {} of {}",
        all.answered.len(),
        all.secrets.len(),
        secrets.len()
    );
}

/// `SS2_ANSWERS_LEVEL` names levels (commas) or `all`; `SS2_ANSWERS_PART=i/n` takes every n-th of
/// them; `SS2_ANSWERS_ONLY` parts of the names of the things to try, or `#` and a number, comma separated; `SS2_ANSWERS_SECONDS` (of
/// play for a chapter), `SS2_ANSWERS_WATCH` and `SS2_ANSWERS_KILLS` say how far to go.
#[test]
fn what_a_player_does_is_answered() {
    let (Ok(dir), Ok(asked)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_ANSWERS_LEVEL"),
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
        seconds: number("SS2_ANSWERS_SECONDS", 240.0),
        watch: number("SS2_ANSWERS_WATCH", 3.0),
        only: std::env::var("SS2_ANSWERS_ONLY").ok(),
        kills: number("SS2_ANSWERS_KILLS", 2.0) as u32,
    };
    for name in super::sweep::asked_levels(&dir, &asked, "SS2_ANSWERS_PART") {
        level(&name, &asks);
    }
}
