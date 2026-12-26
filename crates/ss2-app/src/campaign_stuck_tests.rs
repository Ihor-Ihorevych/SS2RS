//! Where the player can get to, and whether he can leave (roadmap T07-097). Each level is loaded by
//! the app, once from its start and once from each chapter's place, and flooded with the player's
//! own walker (`ss2_physics::controller::Walker`, the level's gravity, the doors and barrier fields
//! as they stand at that chapter's start): from every new cell of a coarse grid he tries 16
//! directions walking, crouched, jumping from where he stands and jumping out of a run (and, where
//! the level has the two power-ups, with the serious speed and the serious jump). Where each try
//! ends is a new cell, a death or a fall out of the level, a place under the floor he started on, or
//! a place inside a wall. It then tells, per start, the places he can get to and **cannot leave**
//! (a closed group of cells that nothing leads out of), the tries that went through a floor, and of
//! everything a player is to touch (items, secrets, detector areas, mounts) what nobody can reach.
//! It judges little: somebody reads it beside the level.
//! How to start it: `docs/SCENARIOS.md`. Needs the game data; what it prints is game content and
//! stays out of the repository.

use super::*;
use ss2_core::math::{Mat4, Vec2};
use ss2_game::entities::{BarrierMover, GameplayWorld, player_entity_id};
use ss2_game::hazards::Killer;
use ss2_game::items::{self, ItemEffect, PowerUpIndex};
use ss2_game::player_hull::{PLAYER_HULL_HEIGHT, PlayerHull};
use ss2_game::power_ups;
use ss2_game::triggers::Toucher;
use ss2_physics::controller::{AirControl, WalkConfig, WalkInput, Walker, WaterPose};
use ss2_physics::query::Shape;
use std::collections::{BTreeMap, BTreeSet};

/// Seconds of one step of a try.
const STEP: f32 = 1.0 / 60.0;
/// Seconds of a walk (or a crouched walk) before its end is looked at.
const WALK: f32 = 0.45;
/// Seconds a run lasts before its jump.
const RUN_UP: f32 = 0.3;
/// Seconds after which a try that is still in the air is given up.
const FLIGHT: f32 = 2.5;
/// The same for a throw by a launch pad or a blast.
const THROWN: f32 = 8.0;
/// The vertical size of a cell, metres.
const BAND: f32 = 0.5;
/// How far the feet's track may go under a floor it started over before it counts as having gone
/// through it, metres.
const THROUGH_SLACK: f32 = 0.05;
/// A closed group of cells with at most this many cells is reported with its way in, every bigger
/// one is told by its size alone.
const SMALL_TRAP: usize = 400;
/// How many closed groups are told per start.
const TRAPS_TOLD: usize = 25;
/// How many of a kind of oddity are told per start.
const TOLD: usize = 12;
/// A blast is tried from every this many cells.
const BLAST_EVERY: u32 = 5;
/// A crouch is tried in a direction where the walk did not get on this far, metres.
const CROUCH_AFTER: f32 = 1.2;
/// A walk that got on less than this across was blocked or went off a ledge, metres.
const SHORT_WALK: f32 = 1.4;
/// A walk that ended this far lower went off a ledge, metres.
const STEEP_DROP: f32 = 0.6;
/// The cell of a fine flood, metres, and its cap.
const FINE: f32 = 0.4;
const FINE_CAP: usize = 1200;
/// How far from a chapter's place (metres across, metres up) a cell counts as "where the chapter
/// goes on".
const GOAL_ACROSS: f32 = 4.0;
const GOAL_UP: f32 = 3.0;

/// A way of trying to leave a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum How {
    Walk,
    Crouch,
    Jump,
    RunJump,
    /// Serious speed and serious jump both on, running and jumping.
    Power,
    /// Thrown off the floor by a blast, at the speed and the angle named.
    Blast,
    /// Thrown by a launch pad, with the keys let go.
    PadStill,
    /// Thrown by a launch pad, with the forward key held.
    PadForward,
}

impl How {
    fn letter(self) -> &'static str {
        match self {
            Self::Walk => "walk",
            Self::Crouch => "crouch",
            Self::Jump => "jump",
            Self::RunJump => "run+jump",
            Self::Power => "power",
            Self::Blast => "blast",
            Self::PadStill => "pad, no keys",
            Self::PadForward => "pad, forward",
        }
    }
}

/// What a try came to.
#[derive(Clone, Debug, PartialEq)]
enum Fate {
    /// On the floor at `at`.
    Lands,
    /// Killed by the volume with this index, or out of the level's heights (`None`).
    Dies(Option<usize>),
    /// Went through a floor: where and how fast it fell (m/s) at the last step.
    Through(Vec3, f32),
    /// Ended inside a wall of the level.
    Inside,
    /// Still in the air when the time was over (or in the water).
    Adrift,
}

struct Outcome {
    at: Vec3,
    /// The body ended crouched.
    crouched: bool,
    fate: Fate,
    /// The fastest fall of the try, metres per second.
    speed: f32,
}

/// The part of a level a flood needs: its world, the player's walker and what kills.
struct Arena<'a> {
    world: &'a dyn SpatialQuery,
    gameplay: &'a GameplayWorld,
    cfg: WalkConfig,
    gravity: Vec3,
    killers: Vec<(String, Mat4, Killer, f32)>,
    lowest: f32,
    highest: f32,
    level: QueryFilter,
    /// Tell every step of the tries.
    trace: std::cell::Cell<bool>,
    /// Whether the level's force fields push him (`SS2_STUCK_FIELDS=0` leaves them out).
    fields: bool,
    /// Areas whose touch by a try's body is noted (T07-099: a door's detection box, a detector a script waits for).
    areas: Vec<(EntityId, ss2_game::triggers::TriggerArea)>,
    /// The ids of [`Self::areas`] a try has been in since [`Self::take_touched`].
    touched: std::cell::RefCell<BTreeSet<EntityId>>,
    /// A flood stops as soon as a try has touched a watched area.
    halt_on_touch: bool,
}

impl<'a> Arena<'a> {
    fn new(
        world: &'a dyn SpatialQuery,
        gameplay: &'a GameplayWorld,
        gravity: Vec3,
        level: QueryFilter,
    ) -> Self {
        let killers = gameplay
            .killers()
            .filter(|(_, k, _)| k.instant || k.abyss)
            .map(|(id, k, placement)| {
                let reach = k.sizes.iter().fold(0.0_f32, |a, b| a.max(b.abs())) + 6.0;
                (
                    gameplay.entity_name(id).unwrap_or("?").to_owned(),
                    placement,
                    k.clone(),
                    reach,
                )
            })
            .collect();
        let (lowest, highest) = gameplay.enemy_height_range();
        Self {
            world,
            gameplay,
            cfg: WalkConfig::PROVISIONAL,
            gravity,
            killers,
            lowest,
            highest,
            level,
            trace: std::cell::Cell::new(false),
            fields: std::env::var("SS2_STUCK_FIELDS").map_or(true, |v| v != "0"),
            areas: Vec::new(),
            touched: std::cell::RefCell::new(BTreeSet::new()),
            halt_on_touch: false,
        }
    }

    /// Note which of `areas` the tries touch (T07-099).
    fn watching(mut self, areas: Vec<(EntityId, ss2_game::triggers::TriggerArea)>) -> Self {
        self.areas = areas;
        self.halt_on_touch = true;
        self
    }

    /// The watched areas the tries have been in, and forget them.
    fn take_touched(&self) -> BTreeSet<EntityId> {
        std::mem::take(&mut self.touched.borrow_mut())
    }

    /// Note the watched areas the body at `feet` is in.
    fn note(&self, feet: Vec3, crouched: bool) {
        let hull = PlayerHull::posed(feet, crouched);
        let toucher = Toucher::player(player_entity_id(0), &hull);
        let mut touched = self.touched.borrow_mut();
        for (id, area) in &self.areas {
            if area.position.distance(feet) <= area.radius + 3.0
                && !touched.contains(id)
                && area.touches(&toucher)
            {
                touched.insert(*id);
            }
        }
    }

    /// Which killer, if any, touches the player standing (or crouched) at `feet`.
    fn killed_by(&self, feet: Vec3, crouched: bool) -> Option<usize> {
        let hull = PlayerHull::posed(feet, crouched);
        let toucher = Toucher::player(player_entity_id(0), &hull);
        self.killers
            .iter()
            .position(|(_, placement, killer, reach)| {
                let centre = placement.w_axis.truncate();
                centre.distance(feet) < *reach && killer.touches(*placement, &toucher)
            })
    }

    /// Whether the body of a player at `feet` is in a wall.
    fn inside(&self, feet: Vec3, crouched: bool) -> bool {
        let height = if crouched {
            self.cfg.crouch_height
        } else {
            self.cfg.height
        };
        let radius = self.cfg.radius - 0.12;
        let low = feet.y + 0.12 + radius;
        let high = feet.y + height - 0.06 - radius;
        if high < low {
            return false;
        }
        let shape = Shape::Capsule {
            half_height: (high - low) * 0.5,
            radius,
        };
        let mut out = Vec::new();
        let at = Vec3::new(feet.x, (low + high) * 0.5, feet.z);
        self.world
            .overlap(&shape, at, &self.level, &mut out)
            .is_ok()
            && out.iter().any(|o| o.collider.is_none())
    }

    /// The height of the floor under `at`, at most `down` below it.
    fn floor_below(&self, at: Vec3, down: f32) -> Option<f32> {
        let ray = Ray::new(at, Vec3::NEG_Y)?;
        let hit = self.world.raycast(&ray, down, &self.level)?;
        (!hit.started_overlapping && hit.normal.y > 0.3).then_some(at.y - hit.distance)
    }

    /// What the body at `feet` touches or is a hair from, in the directions it can move: for the creases (`SS2_STUCK_TRACE`).
    fn contacts(&self, feet: Vec3) -> String {
        let r = self.cfg.radius;
        let top = (self.cfg.height - r).max(r);
        let shape = Shape::Capsule {
            half_height: (top - r) * 0.5,
            radius: r,
        };
        let middle = feet + Vec3::Y * ((r + top) * 0.5);
        let mut out = String::new();
        let mut dirs = vec![Vec3::NEG_Y, Vec3::Y];
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            dirs.push(Vec3::new(a.cos(), 0.0, a.sin()));
            dirs.push(Vec3::new(a.cos(), -0.7, a.sin()).normalize());
        }
        for d in dirs {
            if let Ok(Some(hit)) = self.world.shapecast(&shape, middle, d * 0.06, &self.level) {
                out += &format!(
                    "\n    toward ({:.2},{:.2},{:.2}): {}{:.3} m, normal ({:.2},{:.2},{:.2}), material {}",
                    d.x,
                    d.y,
                    d.z,
                    if hit.started_overlapping {
                        "OVERLAPS, "
                    } else {
                        ""
                    },
                    hit.distance,
                    hit.normal.x,
                    hit.normal.y,
                    hit.normal.z,
                    hit.material.0
                );
            }
        }
        out
    }

    /// The water over `feet`, if any, as the player's walk is given it.
    fn water(&self, feet: Vec3) -> Option<ss2_physics::controller::FluidColumn> {
        self.gameplay.fluid_at(feet, PLAYER_HULL_HEIGHT)
    }

    /// One try from `from` along `yaw`, in `how`; `throw` is what a blast or a launch pad hands
    /// the body: its velocity and its air control.
    fn trial(
        &self,
        from: (Vec3, bool),
        yaw: f32,
        how: How,
        throw: Option<(Vec3, AirControl)>,
        seen: &mut dyn FnMut(Vec3),
    ) -> Outcome {
        let (from, was_crouched) = from;
        let mut walker = Walker::new(from + Vec3::Y * 0.02);
        let mut input = WalkInput {
            yaw,
            crouch: was_crouched,
            ..WalkInput::default()
        };
        // Stand still a moment: the jump latch arms, the feet find the floor.
        for _ in 0..3 {
            input.fluid = self.water(walker.position);
            walker.step(self.world, &self.cfg, self.gravity, &input, STEP);
        }
        let mut out = Outcome {
            at: walker.position,
            crouched: walker.crouched(),
            fate: Fate::Adrift,
            speed: 0.0,
        };
        let power = how == How::Power;
        if power {
            input.speed_multiplier = power_ups::SPEED_MULTIPLIER;
            input.jump_multiplier = power_ups::JUMP_SPEED_MULTIPLIER;
            input.air_power_up = Some(power_ups::JUMP_AIR_CONTROL);
        }
        input.crouch = how == How::Crouch;
        input.wish = Vec2::new(0.0, 1.0);
        if let Some((velocity, air)) = throw {
            walker.launch(velocity, air);
            if how != How::PadForward {
                input.wish = Vec2::ZERO;
            }
        }
        // A throw's flight is long: a pad throws him over a gap.
        let steps = (if throw.is_some() { THROWN } else { FLIGHT } / STEP) as usize;
        let mut flew = throw.is_some();
        let mut through: Option<(Vec3, f32)> = None;
        let mut last = walker.position;
        for step in 0..steps {
            let t = step as f32 * STEP;
            input.jump = match how {
                How::Jump => step == 0,
                How::RunJump | How::Power => t >= RUN_UP && !flew,
                _ => false,
            };
            let fluid = self.water(walker.position);
            input.fluid = fluid;
            if fluid.is_some() && walker.pose() != WaterPose::Land {
                // In the water the jump and the crouch key swim up and down: swim towards the
                // bank and up.
                input.rise = if how == How::Walk || how == How::Crouch {
                    0.0
                } else {
                    1.0
                };
                input.jump = input.rise > 0.0;
            } else {
                input.rise = 0.0;
            }
            let before = walker.position;
            walker.step(self.world, &self.cfg, self.gravity, &input, STEP);
            // A force field (an updraught, a current) pushes him as it does in the game (`push_by_force_fields`).
            if self.fields
                && let Some(velocity) = self.gameplay.step_force_fields(
                    Some((
                        PlayerHull::posed(walker.position, walker.crouched()),
                        walker.velocity,
                    )),
                    STEP,
                )
            {
                if velocity.y > walker.velocity.y + 1.0e-3 {
                    walker.grounded = false;
                }
                walker.velocity = velocity;
            }
            if step % 3 == 0 {
                seen(walker.position);
            }
            if !self.areas.is_empty() {
                self.note(walker.position, walker.crouched());
            }
            if self.trace.get() && step % 60 == 59 {
                eprintln!(
                    "STUCK CONTACTS at {}:{}",
                    at(walker.position),
                    self.contacts(walker.position)
                );
            }
            if self.trace.get() {
                eprintln!(
                    "STUCK TRACE t={:.3} at {} velocity {} {} {:?}",
                    t,
                    at(walker.position),
                    at(walker.velocity),
                    if walker.grounded {
                        "grounded"
                    } else {
                        "airborne"
                    },
                    walker.pose()
                );
            }
            if !walker.position.is_finite() {
                out.fate = Fate::Inside;
                out.at = before;
                return out;
            }
            if !walker.grounded {
                flew = true;
            }
            out.speed = out.speed.max(-walker.velocity.y);
            // Through a floor: the feet's track from over a place to under it. It counts only if
            // the body is still under that floor when the try is over.
            let track = walker.position - before;
            let length = track.length();
            if through.is_none()
                && length > THROUGH_SLACK * 2.0
                && let Some(ray) = Ray::new(before + Vec3::Y * 0.03, track)
                && let Some(hit) = self
                    .world
                    .raycast(&ray, length - THROUGH_SLACK, &self.level)
                && hit.collider.is_none()
                && !hit.started_overlapping
                && hit.normal.y > 0.3
            {
                through = Some((hit.point, length / STEP));
            }
            let crouched = walker.crouched();
            if walker.position.y < self.lowest || walker.position.y > self.highest {
                out.at = walker.position;
                out.fate = Fate::Dies(None);
                return out;
            }
            if let Some(killer) = self.killed_by(walker.position, crouched) {
                out.at = walker.position;
                out.fate = Fate::Dies(Some(killer));
                return out;
            }
            last = walker.position;
            // End: a walk after its time, on the floor; a jump or a throw once it lands.
            let landed = walker.grounded && flew && t > 0.15;
            let walked = matches!(how, How::Walk | How::Crouch) && t >= WALK && walker.grounded;
            let in_water = walker.pose() != WaterPose::Land;
            if landed || walked || (in_water && t > 1.5) {
                break;
            }
        }
        out.at = last;
        out.crouched = walker.crouched();
        let floats = walker.pose() != WaterPose::Land;
        if let Some((point, speed)) = through
            && self
                .floor_below(last + Vec3::Y * 0.6, 0.7)
                .is_some_and(|floor| floor > last.y + 0.12)
        {
            out.fate = Fate::Through(point, speed.max(out.speed));
            return out;
        }
        if walker.grounded || floats {
            out.fate = if self.inside(last, walker.crouched()) {
                Fate::Inside
            } else {
                Fate::Lands
            };
        }
        out
    }
}

/// A cell of the grid.
type Key = (i32, i32, i32);

struct Node {
    at: Vec3,
    /// He is crouched here (a place only a crouch gets to).
    crouched: bool,
    /// The cell, the way and the direction it was first reached by.
    via: Option<(u32, How, u8)>,
}

/// What one flood found.
struct Flood {
    nodes: Vec<Node>,
    edges: Vec<BTreeSet<u32>>,
    /// Cells from which something ended in a death, and by which volume.
    deaths: BTreeMap<u32, BTreeSet<String>>,
    /// Went through a floor: `(from the cell, how, direction, where it hit, speed)`.
    through: Vec<(u32, How, u8, Vec3, f32)>,
    /// Ended inside a wall: `(from the cell, how, direction, where)`.
    inside: Vec<(u32, How, u8, Vec3)>,
    /// Where jumps went through the air, in cells of half a metre.
    air: BTreeSet<Key>,
    /// The cap was reached.
    capped: bool,
    /// The goal was met.
    met: bool,
    /// Stopped because a try touched a watched area ([`Arena::watching`]).
    halted: bool,
    tries: u64,
    cells: BTreeMap<Key, u32>,
}

impl Flood {
    /// Whether a cell near `at` (a cell around it, a band up or down) is known.
    fn knows(&self, at: Vec3, cell: f32) -> bool {
        let (x, y, z) = key_of(at, cell);
        (-1..=1).any(|dx| {
            (-2..=2).any(|dy| (-1..=1).any(|dz| self.cells.contains_key(&(x + dx, y + dy, z + dz))))
        })
    }
}

/// What a flood is asked.
struct Params<'a> {
    cell: f32,
    dirs: u8,
    cap: usize,
    hows: &'a [How],
    /// Only cells within this far across of the point are made.
    region: Option<(Vec3, f32)>,
    /// Stop when this is true of a place a try has been.
    goal: Option<&'a dyn Fn(Vec3) -> bool>,
    /// Whether the places in the air count for the goal, or only where a try came down.
    goal_in_air: bool,
    /// Take the cell nearest to this point next (a search for a way there), not the oldest.
    toward: Option<Vec3>,
}

struct Asks {
    cell: f32,
    dirs: u8,
    cap: usize,
    power: bool,
    blast: bool,
    /// How many things to be touched are looked for with a fine flood, per start.
    refine: usize,
    /// The most cells of the search for the way to the next chapter's place.
    next_cap: usize,
}

fn key_of(at: Vec3, cell: f32) -> Key {
    (
        (at.x / cell).floor() as i32,
        (at.y / BAND).floor() as i32,
        (at.z / cell).floor() as i32,
    )
}

fn flood(arena: &Arena<'_>, seeds: &[Vec3], p: &Params<'_>) -> Flood {
    flood_from(arena, seeds, p, None)
}

/// [`flood`], or the same flood taken up again (T07-099): from the cells of an earlier one, those for which `again` is
/// true tried anew (a door opened near them, something moved), the others only known.
fn flood_from(
    arena: &Arena<'_>,
    seeds: &[Vec3],
    p: &Params<'_>,
    resume: Option<(Flood, &dyn Fn(Vec3) -> bool)>,
) -> Flood {
    let (mut f, mut cells, mut done) = match resume {
        Some((mut f, again)) => {
            let cells = std::mem::take(&mut f.cells);
            let done: Vec<bool> = f.nodes.iter().map(|n| !again(n.at)).collect();
            f.met = false;
            f.capped = false;
            f.halted = false;
            (f, cells, done)
        }
        None => (
            Flood {
                nodes: Vec::new(),
                edges: Vec::new(),
                deaths: BTreeMap::new(),
                through: Vec::new(),
                inside: Vec::new(),
                air: BTreeSet::new(),
                capped: false,
                met: false,
                halted: false,
                tries: 0,
                cells: BTreeMap::new(),
            },
            BTreeMap::new(),
            Vec::new(),
        ),
    };
    for &seed in seeds {
        if cells
            .insert(key_of(seed, p.cell), f.nodes.len() as u32)
            .is_none()
        {
            f.nodes.push(Node {
                at: seed,
                crouched: false,
                via: None,
            });
            f.edges.push(BTreeSet::new());
        }
    }
    let mut next = 0;
    loop {
        let from = if let Some(target) = p.toward {
            let nearest = f
                .nodes
                .iter()
                .enumerate()
                .filter(|(i, _)| !done.get(*i).copied().unwrap_or(false))
                .map(|(i, n)| (i, flat(n.at, target) + 0.5 * (n.at.y - target.y).abs()))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((i, _)) = nearest else { break };
            i as u32
        } else {
            while done.get(next).copied().unwrap_or(false) {
                next += 1;
            }
            if next >= f.nodes.len() {
                break;
            }
            next += 1;
            (next - 1) as u32
        };
        done.resize(f.nodes.len(), false);
        done[from as usize] = true;
        let at = f.nodes[from as usize].at;
        let crouched = f.nodes[from as usize].crouched;
        // How far each direction's walk went across, metres.
        let mut walked = vec![0.0f32; usize::from(p.dirs)];
        let mut dropped = vec![0.0f32; usize::from(p.dirs)];
        for &how in p.hows {
            // A blast is only a probe of the floors (it adds no cell): every few cells, from 8 headings.
            if how == How::Blast && !from.is_multiple_of(BLAST_EVERY) {
                continue;
            }
            for d in 0..p.dirs {
                if how == How::Blast && d % (p.dirs / 8).max(1) != 0 {
                    continue;
                }
                // A jump and a crouch are tried where they may open a way: where the walk did not get
                // on or ended lower down, and from every tenth cell in every direction.
                let frontier =
                    walked[usize::from(d)] < SHORT_WALK || dropped[usize::from(d)] > STEEP_DROP;
                let jump = matches!(how, How::Jump | How::RunJump | How::Power);
                if jump && !frontier && !from.is_multiple_of(10) {
                    continue;
                }
                if how == How::Jump && d % 2 != 0 && !from.is_multiple_of(10) {
                    continue;
                }
                if how == How::Crouch && walked[usize::from(d)] > CROUCH_AFTER {
                    continue;
                }
                let yaw = f32::from(d) * std::f32::consts::TAU / f32::from(p.dirs);
                // A blast is thrown at three angles, from a push of 40 m/s down to a lift.
                let blasts: &[(f32, f32)] = if how == How::Blast {
                    &[(40.0, -0.5), (40.0, 0.3), (25.0, 0.7)]
                } else {
                    &[(0.0, 0.0)]
                };
                for &blast in blasts {
                    f.tries += 1;
                    let jumps = matches!(how, How::Jump | How::RunJump | How::Power);
                    let mut met = false;
                    let air = &mut f.air;
                    let (sin, cos) = yaw.sin_cos();
                    let throw = (how == How::Blast).then(|| {
                        let (speed, up) = blast;
                        let away = Vec3::new(-sin, 0.0, -cos);
                        (
                            away * speed * (1.0 - up * up).max(0.0).sqrt() + Vec3::Y * speed * up,
                            AirControl::default(),
                        )
                    });
                    let o = arena.trial((at, crouched), yaw, how, throw, &mut |at| {
                        if let Some(goal) = p.goal {
                            met |= p.goal_in_air && goal(at);
                        } else if jumps {
                            air.insert(key_of(at, 0.5));
                        }
                    });
                    if let Some(goal) = p.goal
                        && (met || (matches!(o.fate, Fate::Lands) && goal(o.at)))
                    {
                        f.met = true;
                        return f;
                    }
                    if how == How::Walk {
                        walked[usize::from(d)] = flat(at, o.at);
                        dropped[usize::from(d)] = at.y - o.at.y;
                    }
                    match o.fate {
                        Fate::Lands | Fate::Adrift if how == How::Blast => {}
                        Fate::Adrift => {}
                        Fate::Lands => {
                            let key = key_of(o.at, p.cell);
                            let near = p
                                .region
                                .is_none_or(|(centre, radius)| flat(centre, o.at) < radius);
                            let to = match cells.get(&key) {
                                Some(&to) => to,
                                None if !near => continue,
                                None if f.nodes.len() >= p.cap => {
                                    f.capped = true;
                                    continue;
                                }
                                None => {
                                    let to = f.nodes.len() as u32;
                                    cells.insert(key, to);
                                    f.nodes.push(Node {
                                        at: o.at,
                                        crouched: o.crouched,
                                        via: Some((from, how, d)),
                                    });
                                    f.edges.push(BTreeSet::new());
                                    to
                                }
                            };
                            f.edges[from as usize].insert(to);
                        }
                        Fate::Dies(_) if how == How::Blast => {}
                        Fate::Dies(killer) => {
                            let name =
                                killer.map_or("heights".to_owned(), |k| arena.killers[k].0.clone());
                            f.deaths.entry(from).or_default().insert(name);
                            // A death puts him back at the start of the chapter.
                            f.edges[from as usize].insert(0);
                        }
                        Fate::Through(point, speed) => {
                            f.through.push((from, how, d, point, speed));
                        }
                        Fate::Inside => f.inside.push((from, how, d, o.at)),
                    }
                }
            }
        }
        if arena.halt_on_touch && !arena.touched.borrow().is_empty() {
            f.halted = true;
            break;
        }
    }
    f.cells = cells;
    f
}

/// The strongly connected groups of the graph, as `(group of each cell, cells of each group)`.
fn groups(edges: &[BTreeSet<u32>]) -> (Vec<u32>, Vec<Vec<u32>>) {
    let n = edges.len();
    let none = u32::MAX;
    let mut index = vec![none; n];
    let mut low = vec![0u32; n];
    let mut on = vec![false; n];
    let mut group = vec![none; n];
    let mut stack: Vec<u32> = Vec::new();
    let mut all: Vec<Vec<u32>> = Vec::new();
    let mut counter = 0u32;
    let lists: Vec<Vec<u32>> = edges.iter().map(|e| e.iter().copied().collect()).collect();
    for root in 0..n {
        if index[root] != none {
            continue;
        }
        // (node, next edge to look at)
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = counter;
        low[root] = counter;
        counter += 1;
        stack.push(root as u32);
        on[root] = true;
        while let Some(&(v, i)) = work.last() {
            if i < lists[v].len() {
                work.last_mut().expect("just seen").1 += 1;
                let w = lists[v][i] as usize;
                if index[w] == none {
                    index[w] = counter;
                    low[w] = counter;
                    counter += 1;
                    stack.push(w as u32);
                    on[w] = true;
                    work.push((w, 0));
                } else if on[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                work.pop();
                if let Some(&(parent, _)) = work.last() {
                    low[parent] = low[parent].min(low[v]);
                }
                if low[v] == index[v] {
                    let id = all.len() as u32;
                    let mut members = Vec::new();
                    loop {
                        let w = stack.pop().expect("on the stack");
                        on[w as usize] = false;
                        group[w as usize] = id;
                        members.push(w);
                        if w as usize == v {
                            break;
                        }
                    }
                    all.push(members);
                }
            }
        }
    }
    (group, all)
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

fn bbox(points: impl Iterator<Item = Vec3>) -> (Vec3, Vec3) {
    points.fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), p| (lo.min(p), hi.max(p)),
    )
}

/// The tries that lead to a cell from the start of its flood, by kind (the ones that are not walks, in order).
fn route(f: &Flood, node: u32) -> String {
    let mut tries = 0;
    let mut steps: Vec<String> = Vec::new();
    let mut at_node = node;
    while let Some((from, how, _)) = f.nodes[at_node as usize].via {
        tries += 1;
        let (a, b) = (f.nodes[from as usize].at, f.nodes[at_node as usize].at);
        if !matches!(how, How::Walk | How::Crouch) || a.y - b.y > 3.0 {
            steps.push(format!(
                "{} {:+.1} m {:.1} across at {}",
                how.letter(),
                b.y - a.y,
                flat(a, b),
                at(a)
            ));
        }
        at_node = from;
    }
    steps.reverse();
    format!("{tries} tries [{}]", steps.join("; "))
}

/// What the level's scripts do to an entity by its name: the actions called on it (`Open`, `Activate`, `PlayAnim`...), or
/// `none`; `a script names it` when only a condition or an argument does.
fn scripted_with(texts: &[ss2_game::macros::ProgramText], name: &str) -> String {
    let quoted = format!("\"{name}\",");
    let mut actions: BTreeSet<String> = BTreeSet::new();
    let mut named = false;
    for (_, vars, text) in texts {
        if !vars.iter().any(|(n, _)| n == name) && !text.contains(&quoted) {
            continue;
        }
        named = true;
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        for (i, line) in lines.iter().enumerate() {
            if *line == quoted {
                for next in lines.iter().skip(i + 1).take(3) {
                    if let Some(action) = next.strip_prefix("name: \"") {
                        actions.insert(action.trim_end_matches("\",").to_owned());
                    }
                }
            }
        }
    }
    if !actions.is_empty() {
        actions.into_iter().collect::<Vec<_>>().join(", ")
    } else if named {
        "a script names it".to_owned()
    } else {
        "none".to_owned()
    }
}

pub(super) fn at(p: Vec3) -> String {
    format!("({:.1}, {:.1}, {:.1})", p.x, p.y, p.z)
}

/// The same to the centimetre, for a place that is to be tried again with `SS2_STUCK_TRACE`.
fn at2(p: Vec3) -> String {
    format!("{:.3},{:.3},{:.3}", p.x, p.y, p.z)
}

/// What a player is to touch.
struct Target {
    kind: &'static str,
    name: String,
    at: Vec3,
    touches: Box<dyn Fn(Vec3) -> bool>,
    across: f32,
}

fn targets(g: &GameplayWorld) -> Vec<Target> {
    let mut out = Vec::new();
    for item in g.alive_items() {
        let (transform, hull) = (item.model_transform, item.hull);
        let kind = match item.effect() {
            ItemEffect::PowerUp(_) => "power-up",
            ItemEffect::Key => "key",
            ItemEffect::Weapon { .. } | ItemEffect::ComboWeapons { .. } => "weapon",
            ItemEffect::Treasure { .. } => "treasure",
            ItemEffect::Life => "life",
            _ => "item",
        };
        out.push(Target {
            kind,
            name: format!(
                "{}#{} {:?}",
                g.entity_name(item.entity).unwrap_or("?"),
                item.entity.index(),
                item.effect()
            ),
            at: item.position,
            touches: Box::new(move |feet| {
                items::touches_item(transform, &hull, &PlayerHull::standing(feet))
            }),
            across: 1.5,
        });
    }
    let secrets: BTreeSet<EntityId> = g.secrets().map(|(id, _)| id).collect();
    let awaited: BTreeSet<EntityId> = g
        .macros()
        .awaited_events()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    for (id, area) in g.trigger_areas() {
        if area.door {
            continue;
        }
        let kind = if secrets.contains(&id) {
            "secret"
        } else if awaited.contains(&id) {
            "awaited area"
        } else {
            "area"
        };
        let area = area.clone();
        out.push(Target {
            kind,
            name: format!("{}#{}", g.entity_name(id).unwrap_or("?"), id.index()),
            at: area.position,
            across: area.radius + 1.0,
            touches: Box::new(move |feet| {
                area.touches(&Toucher::player(
                    player_entity_id(0),
                    &PlayerHull::standing(feet),
                ))
            }),
        });
    }
    out
}

fn asked(key: &str, or: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(or)
}

/// `SS2_STUCK_LEVEL` names levels (commas) or `all`; `SS2_STUCK_PART=i/n` takes every n-th.
#[test]
fn nowhere_to_be_stuck() {
    let (Ok(dir), Ok(levels)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_STUCK_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let asks = Asks {
        cell: asked("SS2_STUCK_CELL_CM", 200) as f32 / 100.0,
        dirs: asked("SS2_STUCK_DIRS", 16).clamp(8, 64) as u8,
        cap: asked("SS2_STUCK_CAP", 15_000),
        power: asked("SS2_STUCK_POWER", 1) != 0,
        blast: asked("SS2_STUCK_BLAST", 1) != 0,
        refine: asked("SS2_STUCK_REFINE", 60),
        next_cap: asked("SS2_STUCK_NEXT_CAP", 6000),
    };
    let only = std::env::var("SS2_STUCK_CHAPTER").ok();
    let most_starts = asked("SS2_STUCK_STARTS", usize::MAX);
    for level in super::sweep::asked_levels(&dir, &levels, "SS2_STUCK_PART") {
        let began = Instant::now();
        let mut starts: Vec<Option<String>> = vec![only.clone()];
        let mut done: BTreeSet<String> = BTreeSet::new();
        // What a player is to touch, by kind, name and place, and whether some start reaches it.
        let mut things: BTreeMap<String, (&'static str, bool, String, bool)> = BTreeMap::new();
        let mut n_starts = 0;
        let mut capped = false;
        while let Some(chapter) = starts.pop() {
            if chapter.as_ref().is_some_and(|c| done.contains(c)) {
                continue;
            }
            if n_starts >= most_starts {
                break;
            }
            n_starts += 1;
            let mut d = Driver::start_at(&level, chapter.as_deref()).expect("game data");
            d.solid_doors();
            // The items fall to the floor and the scripts boot.
            // `SS2_STUCK_SETTLE` frames more let a chapter's own script open what it opens on a timer.
            for _ in 0..asked("SS2_STUCK_SETTLE", 40) {
                d.frame();
            }
            let session = d.session();
            let g = session.gameplay();
            let chain: Vec<(String, Vec3)> = g
                .chapter_chain()
                .into_iter()
                .filter_map(|id| Some((g.entity_name(id)?.to_owned(), g.chapter_position(id)?)))
                .collect();
            let current = g
                .current_chapter()
                .and_then(|c| g.entity_name(c))
                .unwrap_or("-")
                .to_owned();
            done.insert(current.clone());
            let start = session.feet();
            let fields = g.barrier_set();
            let world = fields.around(session.physics(), BarrierMover::Player);
            let level_filter = QueryFilter {
                mask: Layers::PLATFORM,
                ..QueryFilter::default()
            };
            let arena = Arena::new(&world, g, session.scene().gravity, level_filter);
            if let Ok(who) = std::env::var("SS2_STUCK_SCRIPT") {
                // Which scripts name this entity, and the lines of their programs round the name.
                for (function, vars, text) in g.macros().program_texts() {
                    let named: Vec<&str> = vars
                        .iter()
                        .filter(|(n, e)| {
                            *n == who
                                || g.entity_name(*e) == Some(who.as_str())
                                || who == format!("#{}", e.index())
                        })
                        .map(|(n, _)| n.as_str())
                        .collect();
                    if named.is_empty() {
                        continue;
                    }
                    let lines: Vec<&str> = text.lines().collect();
                    let bound: Vec<String> = vars
                        .iter()
                        .filter(|(n, e)| {
                            *n == who
                                || g.entity_name(*e) == Some(who.as_str())
                                || who == format!("#{}", e.index())
                        })
                        .map(|(n, e)| {
                            format!("{n}=#{} {}", e.index(), g.entity_name(*e).unwrap_or("?"))
                        })
                        .collect();
                    eprintln!(
                        "STUCK SCRIPT function {function} names {who} as {named:?} ({bound:?}), {} lines",
                        lines.len()
                    );
                    let mut last = 0;
                    for (i, line) in lines.iter().enumerate() {
                        if named.iter().any(|n| line.contains(&format!("\"{n}\""))) && i >= last {
                            let window = asked("SS2_STUCK_SCRIPT_LINES", 14);
                            let (from, to) =
                                (i.saturating_sub(window), (i + window).min(lines.len()));
                            for l in &lines[from.max(last)..to] {
                                eprintln!("STUCK SCRIPT | {l}");
                            }
                            eprintln!("STUCK SCRIPT ----");
                            last = to;
                        }
                    }
                }
                return;
            }
            if let Ok(spec) = std::env::var("SS2_STUCK_LOOK") {
                // `x,y,z[,radius]`: what stands round a place: the level's named things, the killers, the heights of the
                // surfaces round it (which are barrier fields, which are the level's own), and what the body touches there.
                let v: Vec<f32> = spec
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .collect();
                let p = Vec3::new(v[0], v[1], v[2]);
                let r = v.get(3).copied().unwrap_or(10.0);
                eprintln!("STUCK LOOK from {current} at {}, {r} m round", at(p));
                // The collision models round it, and whether each has its own collision mesh.
                {
                    let scene = session.scene();
                    let mut told: BTreeSet<String> = BTreeSet::new();
                    for inst in scene.instances.iter().filter(|i| i.collidable) {
                        let m = &scene.models[inst.model as usize];
                        let Some(c) = &m.collision else { continue };
                        let t = &inst.transform;
                        let mat = Mat4::from_scale_rotation_translation(
                            t.scale,
                            t.rotation,
                            t.translation,
                        );
                        if c.positions
                            .iter()
                            .any(|v| mat.transform_point3(*v).distance(p) < r)
                            && told.insert(format!("{} {}", m.name, at(t.translation)))
                        {
                            eprintln!(
                                "STUCK LOOK model {} at {}: {} ({} triangles)",
                                m.name,
                                at(t.translation),
                                if c.from_collision_mesh {
                                    "its collision mesh"
                                } else {
                                    "NO collision mesh: the coarsest render level"
                                },
                                c.indices.len() / 3
                            );
                        }
                    }
                }
                for (id, field, on, matrix) in g.force_fields() {
                    let centre = matrix.transform_point3((field.lo + field.hi) * 0.5);
                    if centre.distance(p) < r + 12.0 {
                        eprintln!(
                            "STUCK LOOK force field {} {} at {}: {:.0} N, {:.0} m/s, drag {}, size {:?}, direction {:?}",
                            g.entity_name(id).unwrap_or("?"),
                            if on { "on" } else { "off" },
                            at(centre),
                            field.force,
                            field.speed,
                            field.drag,
                            field.hi - field.lo,
                            field.direction,
                        );
                    }
                }
                for (id, name) in g.named_entities() {
                    if let Some(pos) = g.entity_position(id)
                        && pos.distance(p) < r
                    {
                        eprintln!(
                            "STUCK LOOK thing {name} ({}) at {} ({:.1} m)",
                            g.entity_class_name(id).unwrap_or_else(|| "?".to_owned()),
                            at(pos),
                            pos.distance(p)
                        );
                    }
                }
                for (name, placement, _, reach) in &arena.killers {
                    let c = placement.w_axis.truncate();
                    if c.distance(p) < r + reach {
                        eprintln!("STUCK LOOK killer {name} at {} reach {reach:.1}", at(c));
                    }
                }
                eprintln!("STUCK LOOK fields in the set: {}", fields.len());
                eprintln!("STUCK LOOK contacts at the place:{}", arena.contacts(p));
                for ring in [0.5f32, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0] {
                    let mut row = String::new();
                    for k in 0..16 {
                        let a = k as f32 * std::f32::consts::TAU / 16.0;
                        let o = Vec3::new(p.x + ring * a.cos(), p.y + 6.0, p.z + ring * a.sin());
                        let ray = Ray::new(o, Vec3::NEG_Y);
                        let with = ray
                            .as_ref()
                            .and_then(|r| arena.world.raycast(r, 14.0, &arena.level));
                        let bare = ray
                            .as_ref()
                            .and_then(|r| session.physics().raycast(r, 14.0, &arena.level));
                        row += &match with {
                            Some(h) => format!(
                                "{:+.1}{}{} ",
                                6.0 - h.distance,
                                if h.normal.y < 0.5 { "s" } else { "" },
                                if bare.is_none_or(|b| (b.distance - h.distance).abs() > 0.05) {
                                    "B"
                                } else {
                                    ""
                                }
                            ),
                            None => "-- ".to_owned(),
                        };
                    }
                    eprintln!(
                        "STUCK LOOK ring {ring:.1} m (height over the place; s steep, B a barrier field): {row}"
                    );
                }
                // The level's own triangles round it, for a test that is not committed (the file is game content).
                if let Ok(file) = std::env::var("SS2_STUCK_DUMP_FILE") {
                    let region =
                        ss2_physics::geometry::Aabb::new(p - Vec3::splat(r), p + Vec3::splat(r));
                    let mut text = String::new();
                    session
                        .physics()
                        .static_triangles(&region, Layers::PLATFORM, &mut |t| {
                            for c in t {
                                text += &format!("{} {} {} ", c.x, c.y, c.z);
                            }
                            text += "\n";
                        });
                    std::fs::write(&file, text).expect("the dump file");
                    let mut walls = String::new();
                    for (custom, t) in fields.faces_near(p - Vec3::splat(r), p + Vec3::splat(r)) {
                        walls += &format!("{} ", u8::from(custom));
                        for c in t {
                            walls += &format!("{} {} {} ", c.x, c.y, c.z);
                        }
                        walls += "\n";
                    }
                    std::fs::write(format!("{file}.barriers"), walls).expect("the dump file");
                    eprintln!("STUCK LOOK triangles written to {file}");
                }
                return;
            }
            if let Ok(spec) = std::env::var("SS2_STUCK_TRACE") {
                // `x,y,z,direction,how` (how: walk, crouch, jump, run): tell every step of that one try.
                let v: Vec<&str> = spec.split(',').collect();
                let num = |i: usize| {
                    v.get(i)
                        .and_then(|s| s.trim().parse::<f32>().ok())
                        .unwrap_or(0.0)
                };
                let how = match v.get(4).copied().unwrap_or("walk") {
                    "crouch" => How::Crouch,
                    "jump" => How::Jump,
                    "run" => How::RunJump,
                    "pad" => How::PadStill,
                    "padforward" => How::PadForward,
                    _ => How::Walk,
                };
                // A pad's throw: `x,y,z,direction,pad,vx,vy,vz`.
                let throw = matches!(how, How::PadStill | How::PadForward)
                    .then(|| (Vec3::new(num(5), num(6), num(7)), AirControl::default()));
                let yaw = num(3) * std::f32::consts::TAU / f32::from(asks.dirs);
                arena.trace.set(true);
                let o = arena.trial(
                    (Vec3::new(num(0), num(1), num(2)), false),
                    yaw,
                    how,
                    throw,
                    &mut |_| {},
                );
                eprintln!("STUCK TRACE ended {:?} at {}", o.fate, at(o.at));
                // What the floor is round about: every surface met going straight down, 0.2 m apart.
                for dz in -4..=4 {
                    let mut row = String::new();
                    for dx in -4..=4 {
                        let p = Vec3::new(
                            num(0) + dx as f32 * 0.2,
                            num(1) + 2.5,
                            num(2) + dz as f32 * 0.2,
                        );
                        let mut hits = Vec::new();
                        if let Some(ray) = Ray::new(p, Vec3::NEG_Y) {
                            arena.world.raycast_all(&ray, 6.0, &arena.level, &mut hits);
                        }
                        let cell: Vec<String> = hits
                            .iter()
                            .map(|h| {
                                format!(
                                    "{:.2}{}",
                                    p.y - h.distance,
                                    if h.normal.y < 0.0 { "v" } else { "" }
                                )
                            })
                            .collect();
                        row += &format!("[{}] ", cell.join(" "));
                    }
                    eprintln!("STUCK GROUND dz {:+.1}: {row}", dz as f32 * 0.2);
                }
                return;
            }
            let (mut has_speed, mut has_jump) = (false, false);
            for item in g.alive_items() {
                match item.effect() {
                    ItemEffect::PowerUp(PowerUpIndex::Speed) => has_speed = true,
                    ItemEffect::PowerUp(PowerUpIndex::Jump) => has_jump = true,
                    _ => {}
                }
            }
            let mut hows = vec![How::Walk, How::Crouch, How::Jump, How::RunJump];
            if asks.power && has_speed && has_jump {
                hows.push(How::Power);
            }
            if std::env::var("SS2_STUCK_HOWS").is_ok_and(|h| h == "walk") {
                // Only what a player does without trying: the walk (the walker jumps up a step of itself).
                hows = vec![How::Walk, How::Crouch];
            } else if asks.blast {
                hows.push(How::Blast);
            }
            let cap = if n_starts == 1 {
                asks.cap
            } else {
                asks.cap / 3
            };
            // The way on: can he get from here to the next chapter's place?
            if let Some(i) = chain.iter().position(|(n, _)| *n == current)
                && let Some((next_name, place)) = chain.get(i + 1)
            {
                let place = *place;
                let goal = |feet: Vec3| {
                    flat(feet, place) < GOAL_ACROSS && (feet.y - place.y).abs() < GOAL_UP
                };
                let way = flood(
                    &arena,
                    &[start],
                    &Params {
                        cell: asks.cell,
                        dirs: asks.dirs,
                        cap: asks.next_cap,
                        hows: &[How::Walk, How::Crouch, How::Jump, How::RunJump],
                        region: None,
                        goal: Some(&goal),
                        goal_in_air: false,
                        toward: Some(place),
                    },
                );
                if way.met {
                    eprintln!(
                        "STUCK NEXT ok {level} {current} to {next_name}: {} cells",
                        way.nodes.len()
                    );
                } else {
                    let nearest = way
                        .nodes
                        .iter()
                        .map(|n| n.at)
                        .min_by(|a, b| a.distance(place).total_cmp(&b.distance(place)));
                    let closest = nearest.map_or(f32::NAN, |n| n.distance(place));
                    // What stands between the nearest cell and the place (a door, a lift, a bridge a script lowers).
                    let mut between = String::new();
                    let texts = g.macros().program_texts();
                    if let Some(c) = nearest {
                        let mid = (c + place) * 0.5;
                        let reach = c.distance(place) * 0.5 + 4.0;
                        let mut told = 0;
                        for (id, name) in g.named_entities() {
                            let Some(pos) = g.entity_position(id) else {
                                continue;
                            };
                            let class = g.entity_class_name(id).unwrap_or_default();
                            let moves = [
                                "Mover",
                                "Door",
                                "Lift",
                                "Elevator",
                                "Teleport",
                                "Ride",
                                "Bridge",
                                "Platform",
                                "Barrier",
                                "ForceField",
                                "Bouncer",
                                "Ladder",
                            ]
                            .iter()
                            .any(|k| class.contains(k) || name.contains(k));
                            if moves && pos.distance(mid) < reach && told < 6 {
                                told += 1;
                                between += &format!(
                                    " {name} ({class}) at {} [script: {}];",
                                    at(pos),
                                    scripted_with(&texts, name)
                                );
                            }
                        }
                        between = format!(
                            "; nearest cell {}, between: {}",
                            at(c),
                            if between.is_empty() {
                                " nothing named"
                            } else {
                                &between
                            }
                        );
                    }
                    // With every barrier field off (what a script's switching them off would give)?
                    let mut without = String::new();
                    if !way.capped {
                        let bare =
                            Arena::new(session.physics(), g, session.scene().gravity, level_filter);
                        let again = flood(
                            &bare,
                            &[start],
                            &Params {
                                cell: asks.cell,
                                dirs: asks.dirs,
                                cap: asks.next_cap,
                                hows: &[How::Walk, How::Crouch, How::Jump, How::RunJump],
                                region: None,
                                goal: Some(&goal),
                                goal_in_air: false,
                                toward: Some(place),
                            },
                        );
                        without = format!(
                            "; with no barrier field: {} ({} cells{})",
                            if again.met { "REACHED" } else { "still not" },
                            again.nodes.len(),
                            if again.capped { ", CAP" } else { "" }
                        );
                    }
                    eprintln!(
                        "STUCK NEXT {} {level} {current} to {next_name} at {}: {} cells{}, closest {closest:.0} m{without}{between}",
                        if way.capped {
                            "NOT COVERED"
                        } else {
                            "NOT REACHED"
                        },
                        at(place),
                        way.nodes.len(),
                        if way.capped { " (CAP)" } else { "" }
                    );
                }
            }
            let flood_began = Instant::now();
            let f = flood(
                &arena,
                &[start],
                &Params {
                    cell: asks.cell,
                    dirs: asks.dirs,
                    cap,
                    hows: &hows,
                    region: None,
                    goal: None,
                    goal_in_air: false,
                    toward: None,
                },
            );
            capped |= f.capped;
            let (group, all) = groups(&f.edges);
            eprintln!(
                "STUCK ==== {level} from {current} at {}: {} cells{}, {} tries in {:.0} s, power {}, {} groups",
                at(start),
                f.nodes.len(),
                if f.capped { " (CAP)" } else { "" },
                f.tries,
                flood_began.elapsed().as_secs_f32(),
                hows.contains(&How::Power),
                all.len()
            );
            let own = group[0];
            // Closed groups: nothing leads out of them, and they are not where the chapter goes on.
            let mut closed: Vec<(usize, u32)> = Vec::new();
            for (id, members) in all.iter().enumerate() {
                let id = id as u32;
                let out = members.iter().any(|&m| {
                    f.edges[m as usize]
                        .iter()
                        .any(|&to| group[to as usize] != id)
                });
                if id != own && !out {
                    closed.push((members.len(), id));
                }
            }
            closed.sort();
            eprintln!(
                "STUCK start's own group {} cells; {} closed groups elsewhere",
                all[own as usize].len(),
                closed.len()
            );
            let mut told = 0;
            for (size, id) in closed {
                let members = &all[id as usize];
                let (lo, hi) = bbox(members.iter().map(|&m| f.nodes[m as usize].at));
                let goal = chain.iter().find(|(_, p)| {
                    members.iter().any(|&m| {
                        let n = f.nodes[m as usize].at;
                        flat(n, *p) < GOAL_ACROSS && (n.y - p.y).abs() < GOAL_UP
                    })
                });
                // How it was first reached.
                let first = members.iter().copied().min().expect("not empty");
                let way = f.nodes[first as usize].via.map_or_else(
                    || "?".to_owned(),
                    |(from, how, dir)| {
                        let a = f.nodes[from as usize].at;
                        let b = f.nodes[first as usize].at;
                        format!(
                            "from {} by {} dir {} ({:+.1} m up, {:.1} m across)",
                            at(a),
                            how.letter(),
                            dir,
                            b.y - a.y,
                            flat(a, b)
                        )
                    },
                );
                // The way there from the start: how many tries of each kind, and the jumps among them.
                let mut tries = 0;
                let mut jumps: Vec<String> = Vec::new();
                let mut at_node = first;
                while let Some((from, how, _)) = f.nodes[at_node as usize].via {
                    tries += 1;
                    if !matches!(how, How::Walk | How::Crouch) {
                        let a = f.nodes[from as usize].at;
                        let b2 = f.nodes[at_node as usize].at;
                        jumps.push(format!(
                            "{} {:+.1} m {:.1} across at {}",
                            how.letter(),
                            b2.y - a.y,
                            flat(a, b2),
                            at(a)
                        ));
                    }
                    at_node = from;
                }
                jumps.reverse();
                let way = format!(
                    "{way}; {tries} tries from the start, {} not walks{}",
                    jumps.len(),
                    if jumps.is_empty() {
                        String::new()
                    } else {
                        format!(" [{}]", jumps.join("; "))
                    }
                );
                let word = match (goal, size > SMALL_TRAP) {
                    (Some(_), _) => "GOAL",
                    (None, true) => "BIG",
                    (None, false) => "CLOSED",
                };
                let deaths = members
                    .iter()
                    .filter_map(|m| f.deaths.get(m))
                    .flatten()
                    .collect::<BTreeSet<_>>();
                // Is it closed to a finer walk too?
                let mut fine = String::new();
                if word == "CLOSED" && told < TRAPS_TOLD {
                    let seeds: Vec<Vec3> = [0, members.len() / 2, members.len() - 1]
                        .iter()
                        .map(|&i| f.nodes[members[i] as usize].at)
                        .collect();
                    let g2 = flood(
                        &arena,
                        &seeds,
                        &Params {
                            cell: FINE,
                            dirs: asks.dirs,
                            cap: FINE_CAP,
                            hows: &[How::Walk, How::Crouch, How::Jump, How::RunJump],
                            region: None,
                            goal: None,
                            goal_in_air: false,
                            toward: None,
                        },
                    );
                    let (group2, all2) = groups(&g2.edges);
                    // Closed groups of the fine flood that are no bigger than the coarse one.
                    let died = !g2.deaths.is_empty();
                    let open = g2.capped || died;
                    let _ = (group2, all2);
                    fine = format!(
                        ", FINE {} cells{}{}",
                        g2.nodes.len(),
                        if g2.capped { " (escapes: CAP)" } else { "" },
                        if died { " (dies out)" } else { "" }
                    );
                    if open {
                        fine += " = not a trap";
                    } else {
                        fine += " = TRAP";
                        told += 1;
                    }
                }
                if word == "CLOSED" && told > TRAPS_TOLD {
                    continue;
                }
                // A force field over it pushes whoever stands in it (the flood does not model that).
                let pushing = g
                    .force_fields()
                    .filter(|(_, field, on, _)| *on && field.force > 0.0)
                    .filter_map(|(id, field, _, m)| {
                        let corners = [field.lo, field.hi].map(|c| m.transform_point3(c));
                        let (flo, fhi) = (corners[0].min(corners[1]), corners[0].max(corners[1]));
                        let near = Vec3::splat(1.0);
                        (flo.cmple(hi + near).all() && fhi.cmpge(lo - near).all()).then(|| {
                            format!(
                                " FORCE FIELD {} ({:.0} N, {:.0} m/s)",
                                g.entity_name(id).unwrap_or("?"),
                                field.force,
                                field.speed
                            )
                        })
                    })
                    .collect::<String>();
                eprintln!(
                    "STUCK {word} {size} cells {} to {}, reached {way}{}{pushing}{}{fine}",
                    at(lo),
                    at(hi),
                    goal.map_or(String::new(), |(n, _)| format!(", where {n} begins")),
                    if deaths.is_empty() {
                        String::new()
                    } else {
                        format!(", deadly {deaths:?}")
                    }
                );
            }
            // Through a floor, and into a wall.
            for (what, list) in [
                (
                    "THROUGH a floor",
                    f.through
                        .iter()
                        .map(|(from, how, dir, p, speed)| (*from, *how, *dir, *p, Some(*speed)))
                        .collect::<Vec<_>>(),
                ),
                (
                    "INSIDE a wall",
                    f.inside
                        .iter()
                        .map(|(from, how, dir, p)| (*from, *how, *dir, *p, None))
                        .collect(),
                ),
            ] {
                let mut by_place: BTreeMap<(i32, i32, i32), usize> = BTreeMap::new();
                for (from, how, dir, point, speed) in &list {
                    let slot = by_place
                        .entry((
                            (point.x / 2.0).floor() as i32,
                            (point.y / 2.0).floor() as i32,
                            (point.z / 2.0).floor() as i32,
                        ))
                        .or_default();
                    *slot += 1;
                    if *slot == 1 && by_place.len() <= TOLD {
                        eprintln!(
                            "STUCK {what} at {} from {}{} by {} dir {dir}{}",
                            at(*point),
                            at2(f.nodes[*from as usize].at),
                            if f.nodes[*from as usize].crouched {
                                " crouched"
                            } else {
                                ""
                            },
                            how.letter(),
                            speed.map_or(String::new(), |s| format!(" at {s:.1} m/s"))
                        );
                    }
                }
                eprintln!(
                    "STUCK {what}: {} times at {} places",
                    list.len(),
                    by_place.len()
                );
            }
            let dying: BTreeSet<&String> = f.deaths.values().flatten().collect();
            eprintln!("STUCK deaths from {} cells, by {:?}", f.deaths.len(), dying);
            // Where he starts: on a floor, not in a wall.
            let below = arena.floor_below(start + Vec3::Y * 0.05, 4.0);
            eprintln!(
                "STUCK START {current}: floor {} under his feet{}",
                below.map_or("NONE within 4 m".to_owned(), |y| format!(
                    "{:.2} m",
                    start.y - y
                )),
                if arena.inside(start, false) {
                    ", INSIDE A WALL"
                } else {
                    ""
                }
            );
            // Every chapter's place: over a floor, not in a wall (the first start tells all of them).
            if n_starts == 1 {
                for (name, place) in &chain {
                    let floor = arena.floor_below(*place + Vec3::Y * 0.05, 30.0);
                    let word = match floor {
                        None if arena.inside(*place, false) => "INSIDE A WALL".to_owned(),
                        None => "NO FLOOR within 30 m under it".to_owned(),
                        Some(y) => format!("floor {:.2} m under it", place.y - y),
                    };
                    eprintln!("STUCK CHAPTER {name} at {}: {word}", at(*place));
                }
            }
            // Launch pads: where does each throw him?
            for (id, b) in g.bouncers() {
                let (Some(dir), Some(place)) = (g.bounce_direction(id), g.bouncer_placement(id))
                else {
                    continue;
                };
                let centre = (place * b.offset).w_axis.truncate();
                let Some(floor) = arena.floor_below(centre + Vec3::Y * 1.0, 8.0) else {
                    eprintln!(
                        "STUCK PAD {} at {}: no floor within 8 m under it",
                        g.entity_name(id).unwrap_or("?"),
                        at(centre)
                    );
                    continue;
                };
                let speed = b.speed.min(if b.max_exit > 0.0 {
                    b.max_exit
                } else {
                    b.speed
                });
                let yaw = (-dir.x).atan2(-dir.z);
                let mut dies = false;
                // A throw straight up has no heading of its own: steer him every way (8 headings).
                let mut tries = vec![(How::PadStill, yaw, 0), (How::PadForward, yaw, 0)];
                if dir.y.abs() > 0.95 {
                    tries.clear();
                    tries.push((How::PadStill, yaw, 0));
                    for k in 0..8 {
                        tries.push((
                            How::PadForward,
                            k as f32 * std::f32::consts::TAU / 8.0,
                            k * 45 + 1,
                        ));
                    }
                }
                for (how, yaw, heading) in tries {
                    let o = arena.trial(
                        (Vec3::new(centre.x, floor, centre.z), false),
                        yaw,
                        how,
                        Some((dir * speed, b.air_control)),
                        &mut |_| {},
                    );
                    dies |= matches!(o.fate, Fate::Dies(_));
                    let word = match &o.fate {
                        Fate::Lands if f.knows(o.at, asks.cell) => {
                            "lands in the flooded area".to_owned()
                        }
                        Fate::Lands => "LANDS WHERE THE FLOOD WAS NOT".to_owned(),
                        Fate::Dies(k) => format!(
                            "DIES ({})",
                            k.map_or("heights", |k| arena.killers[k].0.as_str())
                        ),
                        Fate::Through(point, speed) => {
                            format!("THROUGH a floor at {} ({speed:.0} m/s)", at(*point))
                        }
                        Fate::Inside => "INSIDE A WALL".to_owned(),
                        Fate::Adrift => "still in the air after the time".to_owned(),
                    };
                    let how_text = if heading > 0 {
                        format!("{} heading {}", how.letter(), heading - 1)
                    } else {
                        how.letter().to_owned()
                    };
                    eprintln!(
                        "STUCK PAD {}{}{} at {} {:.0} m/s dir ({:.2}, {:.2}, {:.2}), {}: {} at {} ({:.0} m across, {:+.0} m up)",
                        g.entity_name(id).unwrap_or("?"),
                        if b.active { "" } else { " (not active)" },
                        if f.knows(Vec3::new(centre.x, floor, centre.z), asks.cell) {
                            " (he can walk to it)"
                        } else {
                            " (not in his flood)"
                        },
                        at(centre),
                        speed,
                        dir.x,
                        dir.y,
                        dir.z,
                        how_text,
                        word,
                        at(o.at),
                        flat(o.at, centre),
                        o.at.y - floor
                    );
                }
                if dies {
                    // Can he walk to it from here at all?
                    let place = Vec3::new(centre.x, floor, centre.z);
                    let goal = |feet: Vec3| {
                        flat(feet, place) < GOAL_ACROSS && (feet.y - place.y).abs() < GOAL_UP
                    };
                    let way = flood(
                        &arena,
                        &[start],
                        &Params {
                            cell: asks.cell,
                            dirs: asks.dirs,
                            cap: asks.next_cap,
                            hows: &[How::Walk, How::Crouch, How::Jump, How::RunJump],
                            region: None,
                            goal: Some(&goal),
                            goal_in_air: false,
                            toward: Some(place),
                        },
                    );
                    let nearest = way
                        .nodes
                        .iter()
                        .enumerate()
                        .min_by(|a, b| a.1.at.distance(place).total_cmp(&b.1.at.distance(place)))
                        .map(|(i, _)| i as u32);
                    eprintln!(
                        "STUCK PADWAY {} at {} from {current}: {} ({} cells{}){}",
                        g.entity_name(id).unwrap_or("?"),
                        at(place),
                        if way.met {
                            "he can walk to it"
                        } else {
                            "NOT REACHED"
                        },
                        way.nodes.len(),
                        if way.capped { ", CAP" } else { "" },
                        if way.met {
                            nearest.map_or(String::new(), |n| format!(": {}", route(&way, n)))
                        } else {
                            String::new()
                        }
                    );
                }
            }
            // Pools: can he get out of every one?
            for (id, fluid, place) in g.fluids() {
                let corners = [fluid.min, fluid.max].map(|c| place.transform_point3(c));
                let (lo, hi) = (corners[0].min(corners[1]), corners[0].max(corners[1]));
                if hi.y - lo.y < 0.8 {
                    continue;
                }
                let mut tried = 0;
                let mut stuck = 0;
                for (i, k) in [(0.5, 0.5), (0.2, 0.2), (0.8, 0.8), (0.2, 0.8), (0.8, 0.2)] {
                    let x = lo.x + (hi.x - lo.x) * i;
                    let z = lo.z + (hi.z - lo.z) * k;
                    let top = Vec3::new(x, hi.y - 0.3, z);
                    let Some(bottom) = arena.floor_below(top, 40.0) else {
                        continue;
                    };
                    if arena.water(Vec3::new(x, bottom, z)).is_none() {
                        continue;
                    }
                    tried += 1;
                    let out = |feet: Vec3| arena.water(feet).is_none();
                    let g2 = flood(
                        &arena,
                        &[Vec3::new(x, bottom + 0.02, z)],
                        &Params {
                            cell: 0.6,
                            dirs: asks.dirs,
                            cap: 700,
                            hows: &[How::Walk, How::Jump, How::RunJump],
                            region: None,
                            goal: Some(&out),
                            goal_in_air: false,
                            toward: None,
                        },
                    );
                    if !g2.met && !g2.deaths.is_empty() {
                        // A pool that kills (acid, lava) is not one to get out of.
                        eprintln!(
                            "STUCK pool {} kills him: {} deaths from its bottom",
                            g.entity_name(id).unwrap_or("?"),
                            g2.deaths.len()
                        );
                    } else if !g2.met {
                        stuck += 1;
                        eprintln!(
                            "STUCK POOL {} (box {} to {}, density {}): from its bottom at {} he does not get out: {} cells{}",
                            g.entity_name(id).unwrap_or("?"),
                            at(lo),
                            at(hi),
                            arena
                                .water(Vec3::new(x, bottom, z))
                                .map_or(0.0, |c| c.density),
                            at(Vec3::new(x, bottom, z)),
                            g2.nodes.len(),
                            if g2.capped { " (CAP)" } else { "" }
                        );
                    }
                }
                if tried > 0 && stuck == 0 {
                    eprintln!(
                        "STUCK pool {} ({:.0} x {:.1} x {:.0} m): out from all {tried} places tried",
                        g.entity_name(id).unwrap_or("?"),
                        hi.x - lo.x,
                        hi.y - lo.y,
                        hi.z - lo.z
                    );
                }
            }
            // What there is to touch: the cells and the jumps' air first, then a fine flood near it.
            let mut budget = asks.refine;
            let mut list = targets(g);
            // The next chapter's place: the way on, the first thing to ask of every start.
            if let Some(i) = chain.iter().position(|(n, _)| *n == current)
                && let Some((next, place)) = chain.get(i + 1)
            {
                let place = *place;
                list.push(Target {
                    kind: "next chapter",
                    name: format!("{next} from {current}"),
                    at: place,
                    across: GOAL_ACROSS,
                    touches: Box::new(move |feet| {
                        flat(feet, place) < GOAL_ACROSS && (feet.y - place.y).abs() < GOAL_UP
                    }),
                });
            }
            // Likely things first.
            list.sort_by_key(|t| match t.kind {
                "next chapter" => 0,
                "area" => 2,
                _ => 1,
            });
            for t in list {
                let id = format!("{} {} {}", t.kind, t.name, at(t.at));
                let entry =
                    things
                        .entry(id)
                        .or_insert((t.kind, false, "no cell near".to_owned(), true));
                if entry.1 {
                    continue;
                }
                let reach = t.across + 8.0;
                let near: Vec<Vec3> = f
                    .nodes
                    .iter()
                    .map(|n| n.at)
                    .filter(|n| flat(*n, t.at) < reach && n.y > t.at.y - 8.0 && n.y < t.at.y + 3.0)
                    .collect();
                if near.iter().any(|&n| (t.touches)(n)) {
                    *entry = (t.kind, true, String::new(), false);
                    continue;
                }
                if near.is_empty() {
                    entry.2 = format!("no cell within {reach:.0} m across of it");
                    entry.3 = f.capped;
                    continue;
                }
                if budget == 0 {
                    entry.2 = "not looked at (budget)".to_owned();
                    entry.3 = true;
                    continue;
                }
                budget -= 1;
                let goal = |feet: Vec3| (t.touches)(feet);
                let g2 = flood(
                    &arena,
                    &near,
                    &Params {
                        cell: FINE,
                        dirs: asks.dirs,
                        cap: FINE_CAP / 2,
                        hows: &[How::Walk, How::Jump, How::RunJump],
                        region: Some((t.at, t.across + 6.0)),
                        goal: Some(&goal),
                        goal_in_air: true,
                        toward: None,
                    },
                );
                if g2.met {
                    *entry = (t.kind, true, String::new(), false);
                } else {
                    let closest = g2
                        .nodes
                        .iter()
                        .map(|n| n.at)
                        .chain(near.iter().copied())
                        .min_by(|a, b| {
                            a.distance(t.at)
                                .partial_cmp(&b.distance(t.at))
                                .expect("finite")
                        });
                    entry.2 = format!(
                        "looked for from {} cells near: {} fine cells{}, nothing touches it; closest {}",
                        near.len(),
                        g2.nodes.len(),
                        if g2.capped { " (CAP)" } else { "" },
                        closest.map_or_else(String::new, |c| format!(
                            "{:.1} m at {}",
                            c.distance(t.at),
                            at(c)
                        ))
                    );
                    entry.3 = false;
                }
            }
            drop(arena);
            if only.is_none() && starts.is_empty() {
                starts = chain
                    .into_iter()
                    .rev()
                    .map(|(n, _)| n)
                    .filter(|c| !done.contains(c))
                    .map(Some)
                    .collect();
            }
        }
        // Everything a player is to touch: reached from any start?
        let mut total: BTreeMap<&str, (usize, usize, usize)> = BTreeMap::new();
        for (id, (kind, reached, why, uncovered)) in &things {
            let slot = total.entry(kind).or_default();
            slot.0 += 1;
            if *reached {
                slot.1 += 1;
            } else if *uncovered {
                slot.2 += 1;
                eprintln!("STUCK NOT COVERED {level} {id}: {why}");
            } else {
                eprintln!("STUCK UNREACHED {level} {id}: {why}");
            }
        }
        for (kind, (all, reached, uncovered)) in &total {
            eprintln!(
                "STUCK REACH {level} {kind}: {reached} of {all}, {uncovered} not covered by the floods"
            );
        }
        eprintln!(
            "STUCK DONE {level}: {n_starts} starts{} in {:.0} s",
            if capped { ", a flood was capped" } else { "" },
            began.elapsed().as_secs_f32()
        );
    }
}

/// The groups of a small graph: 0 and 1 lead to each other and to 2, which leads nowhere, and 3
/// leads to itself only.
#[test]
fn groups_tell_the_cells_nothing_leads_out_of() {
    let edges: Vec<BTreeSet<u32>> = vec![[1, 2].into(), [0].into(), BTreeSet::new(), [3].into()];
    let (group, all) = groups(&edges);
    assert_eq!(all.len(), 3);
    assert_eq!(group[0], group[1]);
    assert_ne!(group[0], group[2]);
    assert_ne!(group[2], group[3]);
    let closed = |id: u32| {
        all[id as usize]
            .iter()
            .all(|&m| edges[m as usize].iter().all(|&to| group[to as usize] == id))
    };
    assert!(!closed(group[0]));
    assert!(closed(group[2]));
    assert!(closed(group[3]));
}

/// A cell is known from the cells next to it and the bands above and below.
#[test]
fn a_cell_is_known_from_its_neighbours() {
    let mut f = Flood {
        nodes: Vec::new(),
        edges: Vec::new(),
        deaths: BTreeMap::new(),
        through: Vec::new(),
        inside: Vec::new(),
        air: BTreeSet::new(),
        capped: false,
        met: false,
        halted: false,
        tries: 0,
        cells: BTreeMap::new(),
    };
    f.cells.insert(key_of(Vec3::new(10.0, 3.0, 10.0), 2.0), 0);
    assert!(f.knows(Vec3::new(11.9, 3.2, 10.1), 2.0));
    assert!(f.knows(Vec3::new(12.5, 2.4, 8.5), 2.0));
    assert!(!f.knows(Vec3::new(16.0, 3.0, 10.0), 2.0));
    assert!(!f.knows(Vec3::new(10.0, 9.0, 10.0), 2.0));
}

#[path = "campaign_ways_tests.rs"]
mod ways;

#[path = "campaign_lifts_tests.rs"]
pub(super) mod lifts;
